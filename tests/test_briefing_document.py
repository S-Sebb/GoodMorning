"""Native briefing validation, evidence preservation, saving and browser compatibility."""

import contextlib
import copy
import hashlib
import importlib.util
import io
import json
import re
import sys
import tempfile
import unittest
from datetime import UTC, datetime, timedelta
from pathlib import Path
from unittest.mock import patch
from urllib.error import HTTPError
from urllib.request import urlopen

from support import TEMP_ROOT, FakeChamber, HTTPFixture, returning_viewer

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from benchmarks.briefing_format import compact, fixtures

from goodmorning.briefings import briefing_document as native
from goodmorning.briefings import briefing_glance as glance
from goodmorning.briefings import briefing_layout as layout
from goodmorning.briefings import briefing_web as web
from goodmorning.records import state
from goodmorning.web.briefing_server import BrowserApp

DATE = "2034-03-17"


def document(kind="gm"):
    sample = next(sample for sample in fixtures() if sample["kind"] == kind)
    doc = compact(sample)
    for section in doc["sections"]:
        for index, value in enumerate(section[1]):
            if value[0] == "table":
                section[1][index] = ["agenda", value[2]]
    return doc


class DocumentTests(unittest.TestCase):
    def test_all_equal_content_fixture_shapes_validate(self):
        for sample in fixtures():
            doc = compact(sample)
            self.assertEqual(native.parse(native.encode(doc)), doc)

    def test_all_fixture_facts_notes_and_source_urls_survive_direct_rendering(self):
        for sample in fixtures():
            doc = compact(sample)
            page = web.edition(
                doc, sample["date"], sample["kind"], {sample["kind"]: True}
            )
            expected = [doc["greeting"], doc["opening"]]
            # Section notes and the closing line stay in the data but are no longer shown (#372).
            self.assertNotIn(native.escaped(doc["closing"]), page)
            urls = []
            for section in doc["sections"]:
                expected.extend(
                    part
                    for part in native.split_dated_title(
                        native.section_title(section, sample["date"])
                    )
                    if part
                )
                for value in section[1]:
                    tag = value[0]
                    if tag == "p":
                        expected.append(value[1])
                    elif tag == "weather":
                        for row in value[1]:
                            expected.extend(
                                item for item in row[1:3] if item is not None
                            )
                    elif tag == "agenda":
                        for row in value[1]:
                            expected.extend(row)
                    elif tag == "tasks":
                        for row in value[1]:
                            expected.extend(row[1:])
                    elif tag == "news":
                        expected.append(value[1])
                        for headline, summary, refs in value[2]:
                            expected.extend(
                                [headline, summary] + [label for label, _ in refs]
                            )
                            urls.extend(url for _, url in refs)
            for value in expected:
                self.assertIn(native.escaped(value), page, sample["name"])
            for url in urls:
                self.assertIn('href="' + native.escaped(url) + '"', page)

    def test_native_renderer_never_calls_markdown_or_prose_layout_inference(self):
        doc = document()
        page = web.edition(doc, DATE, "gm", {"gm": True})
        for value in (
            "weather-tile",
            'class="story',
            "agenda-event",
            "task-card",
            'src="briefing.js"',
        ):
            self.assertIn(value, page)

    def test_agenda_groups_make_tomorrow_weekday_and_later_dates_prominent(self):
        doc = {
            "v": 1,
            "greeting": "Hello",
            "opening": "Plan ahead",
            "sections": [
                [
                    "schedule",
                    [
                        [
                            "agenda",
                            [
                                [
                                    "2026-10-12",
                                    "09:00",
                                    "First",
                                    "Room one",
                                    "Bring notes",
                                ],
                                ["2026-10-12", "11:00", "Second", "Room two", ""],
                                ["2026-10-13", "10:30", "Third", "Online", "Join link"],
                            ],
                        ]
                    ],
                ]
            ],
        }
        original = copy.deepcopy(doc)
        for kind in ("gm", "gn"):
            page = web.edition(doc, "2026-10-11", kind, {kind: True})
            self.assertEqual(page.count('class="agenda-day"'), 2)
            # Tomorrow shows no date beside it, but screen readers still hear it.
            self.assertIn(
                '>Tomorrow</bdi><span class="visually-hidden">, <span lang="en" data-ui-full-date="2026-10-12">Monday, October 12</span></span>',
                page,
            )
            self.assertIn("Tuesday, October 13", page)
            self.assertEqual(page.count('class="agenda-event"'), 3)
            self.assertLess(page.index("<h4>First"), page.index("<h4>Second"))
            self.assertLess(page.index("<h4>Second"), page.index("<h4>Third"))
        self.assertEqual(doc, original)

    def test_agenda_relative_day_is_pinned_and_legacy_date_text_is_not_guessed(self):
        value = [
            "agenda",
            [
                [day, "09:00", "Event", "", ""]
                for day in (
                    "2026-12-31",
                    "2027-01-01",
                    "2027-01-04",
                    "Date TBC",
                    "<script>unsafe</script>",
                    "",
                )
            ],
        ]
        page = native.render_block(value, {}, "2026-12-31")
        self.assertIn('>Today</bdi><span class="visually-hidden">', page)
        self.assertIn('>Tomorrow</bdi><span class="visually-hidden">', page)
        self.assertIn(
            "data-ui-year>Monday, January 4, 2027", page
        )  # Another year is named.
        self.assertIn("Date TBC", page)
        self.assertNotIn("<script>unsafe", page)
        self.assertEqual(page.count("data-ui-full-date="), 3)
        self.assertEqual(page.count('<ol class="agenda-events">'), 6)
        self.assertEqual(page.count("</ol>"), 6)

    def test_flexible_work_renders_without_timed_events_and_preserves_dates_and_status(
        self,
    ):
        from goodmorning.web import language as ui

        doc = {
            "v": 1,
            "greeting": "Hello",
            "opening": "Plan ahead",
            "sections": [
                [
                    "tomorrow",
                    [
                        [
                            "flexible",
                            [
                                [
                                    "2026-10-12",
                                    "open",
                                    "Upload reimbursement",
                                    "Due tomorrow; no fixed time.",
                                ],
                                [
                                    "2026-10-12",
                                    "partial",
                                    "Ask about the experiment",
                                    "Keep the reported progress.",
                                ],
                                [
                                    "",
                                    "blocked",
                                    "Undated work <script>bad</script>",
                                    "Awaiting a decision.",
                                ],
                            ],
                        ]
                    ],
                ]
            ],
        }
        original = copy.deepcopy(doc)
        self.assertEqual(native.parse(native.encode(doc)), doc)
        for language in ("en", "zh-CN"):
            token = ui.CURRENT.set(language)
            try:
                page = web.edition(doc, "2026-10-11", "gn", {"gn": True})
                labels = [
                    ui.ui(label)
                    for label in ("Flexible schedule", "No date assigned", "Tomorrow")
                ]
            finally:
                ui.CURRENT.reset(token)
            for label in labels:
                self.assertIn(label, page)
            self.assertEqual(page.count('class="flexible-group"'), 2)
            self.assertEqual(page.count('class="task-card task"'), 3)
            self.assertNotIn('class="agenda-event"', page)
            self.assertNotIn('class="event-time"', page)
            self.assertIn("&lt;script&gt;bad&lt;/script&gt;", page)
            self.assertIn('data-ui-text="Partial"', page)
            self.assertIn('data-ui-text="Blocked"', page)
        self.assertEqual(doc, original)

    def test_flexible_block_requires_valid_shape_and_schedule_placement(self):
        flexible = ["flexible", [["2026-10-12", "open", "Untimed task", ""]]]
        agenda = ["agenda", [["2026-10-12", "TBC", "Appointment time unknown", "", ""]]]
        doc = {
            "v": 1,
            "greeting": "Hello",
            "opening": "Plan ahead",
            "sections": [["schedule", [agenda, flexible]]],
        }
        page = web.edition(doc, "2026-10-11", "gm", {"gm": True})
        self.assertLess(
            page.index('class="agenda"'), page.index('class="flexible-schedule"')
        )
        self.assertIn("TBC", page)
        bad_blocks = [
            ["flexible", []],
            ["flexible", [["Tomorrow", "open", "Task", ""]]],
            ["flexible", [["2026-02-30", "open", "Task", ""]]],
            ["flexible", [["20261012", "open", "Task", ""]]],
            ["flexible", [["2026-10-12", "complete", "Task", ""]]],
            ["flexible", [["2026-10-12", "open", "", ""]]],
            ["flexible", [["2026-10-12", "open", "Task"]]],
            ["flexible", [[None, "open", "Task", ""]]],
        ]
        for value in bad_blocks:
            changed = copy.deepcopy(doc)
            changed["sections"][0][1] = [value]
            with self.subTest(value=value), self.assertRaises(ValueError):
                native.validate(changed)
        for tag in ("notes", "reminders", "must-do"):
            changed = copy.deepcopy(doc)
            changed["sections"][0][0] = tag
            with self.assertRaisesRegex(ValueError, "belong in schedule or tomorrow"):
                native.validate(changed)
        doc["sections"][0][1] = [flexible, agenda]
        with self.assertRaisesRegex(ValueError, "before flexible"):
            native.validate(doc)

    def test_authoring_rejects_repeated_task_cards_but_keeps_historical_readability(
        self,
    ):
        scheduled = [
            "schedule",
            [
                [
                    "flexible",
                    [["2026-10-12", "open", "Project: prepare review", "Due today."]],
                ]
            ],
        ]
        required = [
            "must-do",
            [["tasks", [["open", "Project: prepare review", "A project step."]]]],
        ]
        optional = [
            "nice-to-do",
            [["tasks", [["open", "Project: prepare review", "Optional."]]]],
        ]
        cases = (
            [scheduled, required],
            [required, scheduled],
            [required, optional],
            [required, required],
            [["must-do", [["tasks", [required[1][0][1][0]] * 2]]]],
        )
        for sections in cases:
            doc = {
                "v": 1,
                "greeting": "Hello.",
                "opening": "Current work.",
                "sections": copy.deepcopy(sections),
            }
            with self.subTest(sections=sections):
                self.assertEqual(native.parse(native.encode(doc)), doc)
                with self.assertRaisesRegex(
                    ValueError, "duplicate task card.*already listed at"
                ):
                    native.validate_task_ownership(doc)
                page = web.edition(doc, DATE, "gm", {"gm": True})
                self.assertEqual(page.count('class="task-card task"'), 2)

    def test_task_ownership_normalizes_whitespace_not_meaning_and_retains_recurrence(
        self,
    ):
        doc = {
            "v": 1,
            "greeting": "Hello.",
            "opening": "Current work.",
            "sections": [
                [
                    "schedule",
                    [
                        [
                            "flexible",
                            [
                                ["2026-10-12", "open", "Daily review", ""],
                                ["2026-10-13", "open", "Daily review", ""],
                            ],
                        ]
                    ],
                ],
                [
                    "must-do",
                    [["tasks", [["open", "Project: compare two settings", ""]]]],
                ],
                [
                    "nice-to-do",
                    [["tasks", [["open", "Project: compare three settings", ""]]]],
                ],
            ],
        }
        self.assertIs(native.validate_task_ownership(native.validate(doc)), doc)
        doc["sections"][0][1][0][1].append(
            ["2026-10-12", "partial", "Daily  review", ""]
        )
        with self.assertRaisesRegex(ValueError, "duplicate task card"):
            native.validate_task_ownership(doc)
        doc["sections"][0][1][0][1] = [
            ["", "open", "核对报告", ""],
            ["", "open", "核对报告", ""],
        ]
        with self.assertRaisesRegex(ValueError, "duplicate task card"):
            native.validate_task_ownership(doc)

    def test_project_section_labels_are_localized_and_custom_titles_are_preserved(self):
        for tag, english, chinese in (
            ("must-do", "Project steps", "项目推进"),
            ("nice-to-do", "Optional project steps", "可选项目推进"),
        ):
            section = [tag, [["tasks", [["open", "Project: next step", ""]]]]]
            self.assertEqual(native.section_title(section, DATE), english)
            self.assertEqual(native.section_title(section, DATE, "zh-CN"), chinese)
            section.extend(["", "My saved title"])
            self.assertEqual(
                native.section_title(section, DATE, "zh-CN"), "My saved title"
            )

    def test_morning_headline_limit_counts_characters_per_language(self):
        native.headline("牙" * 30, "zh-CN")
        with self.assertRaises(ValueError):
            native.headline("牙" * 31, "zh-CN")

    def test_headline_with_the_greeting_or_name_is_the_hello_swapped_in(self):
        for value, lang in (
            ("Good morning, Sam.", "en"),
            ("Hi! Dentist at 10:30", "en"),
            ("Sam, dentist at 10:30", "en"),
            ("Sam! Dentist at 10:30", "en"),
            ("Sam — dentist at 10:30", "en"),
            ("早上好，Sam。", "zh-CN"),
            ("晚上好，明天发两份报告", "zh-CN"),
            ("小林，10:30 看牙", "zh-CN"),
        ):
            with (
                self.subTest(value=value),
                self.assertRaisesRegex(ValueError, "swapped"),
            ):
                native.headline(value, lang, "Sam" if lang == "en" else "小林")
        # A greeting word inside the day's news, or the name anywhere but addressing the user, stays.
        native.headline("Sam's farewell at 18:00", "en", "Sam")
        native.headline("18:00 给小林送行", "zh-CN", "小林")
        native.headline("Dentist at 10:30, then Samba class", "en", "Sam")
        native.headline("Morning run, then dentist at 10:30", "en", "Sam")
        native.headline("10:30 看牙，还要买食品", "zh-CN", "Sam")

    def test_headline_rejects_only_weather_the_cards_contradict(self):
        frame = {
            "start": "2026-10-13T06:00",
            "past": 2,
            "hours": [[11, 5, 20]] * 9 + [[15, 70, 20]] * 9,
            "sun": [],
            "night": [],
            "snow": False,
            "links": {},
        }
        schedule = [
            "schedule",
            [
                [
                    "events",
                    [
                        ["a" * 16, 1, "2026-10-13", "09:30", "Team check-in", "", ""],
                        ["b" * 16, 1, "2026-10-14", "09:30", "春雪展", "", ""],
                    ],
                ]
            ],
            "",
            "Schedule",
        ]
        weather = [
            "weather",
            [["weather", [["temperature", "Light jacket."]], frame]],
            "",
            "Weather",
        ]
        failed = [
            "weather",
            [["p", "This edition could not obtain the weather."]],
            "",
            "Weather",
        ]
        headline = lambda words, sections: native.headline_facts(
            {"greeting": words[0], "opening": words[1], "sections": sections}
        )
        frameless = [
            "weather",
            [["weather", [["temperature", "12°C (10–14°C)", "Mild."]]]],
            "",
            "Weather",
        ]
        dry = [
            "weather",
            [["outlook", 4, 12, "cloud", ["dry"], None, None, [["jacket"]]]],
            "",
            "Weather tomorrow",
        ]
        tasks = [
            "must-do",
            [["tasks", [["open", "Submit Rain Garden proposal", "Due today."]]]],
            "",
            "Must do",
        ]
        # The card's words mention rain; its hours say dry.
        drizzle = [
            "weather",
            [
                [
                    "weather",
                    [["precipitation", "Dry", "Up to 10% chance of rain."]],
                    {**frame, "hours": [[11, 10, 20]] * 18},
                ]
            ],
            "",
            "Weather",
        ]
        sunny = [
            "weather",
            [["outlook", 4, 12, "sun", ["dry"], None, None, [["jacket"]]]],
            "",
            "Weather tomorrow",
        ]
        # Rain from 21:00.
        night_rain = [
            "weather",
            [
                [
                    "weather",
                    [["temperature", "11°C", "Jacket."]],
                    {**frame, "hours": [[11, 5, 20]] * 15 + [[11, 70, 20]] * 3},
                ]
            ],
            "",
            "Weather",
        ]
        partly = [
            "weather",
            [["outlook", 4, 12, "partly", ["dry"], None, None, [["jacket"]]]],
            "",
            "Weather tomorrow",
        ]
        unknown = [
            "weather",
            [["outlook", 4, 12, "cloud", ["unknown"], None, None, [["jacket"]]]],
            "",
            "Weather tomorrow",
        ]
        likely_rain = [
            "weather",
            [["outlook", 4, 12, "rain", ["likely", "rain"], None, None, [["jacket"]]]],
            "",
            "Weather tomorrow",
        ]
        frozen = [
            "weather",
            [["outlook", -4, 3, "cloud", ["dry"], None, "ice", [["warm-coat"]]]],
            "",
            "Weather tomorrow",
        ]
        warm = [
            "weather",
            [
                [
                    "weather",
                    [["temperature", "22°C", "Light clothes."]],
                    {**frame, "hours": [[22, 10, 20]] * 18},
                ]
            ],
            "",
            "Weather",
        ]
        snowy_evening = [
            "weather",
            [
                [
                    "weather",
                    [["temperature", "-1°C", "Warm coat."]],
                    {
                        **frame,
                        "start": "2026-10-13T16:00",
                        "hours": [[-1, 80, 20]] * 18,
                        "snow": True,
                    },
                ]
            ],
            "",
            "Weather",
        ]
        mild = [
            "weather",
            [["outlook", 12, 20, "cloud", ["dry"], None, None, [["jacket"]]]],
            "",
            "Weather tomorrow",
        ]
        cool_then_warm = [
            "weather",
            [
                [
                    "weather",
                    [["temperature", "12–22°C", "Layers."]],
                    {**frame, "hours": [[12, 10, 20]] * 6 + [[22, 10, 20]] * 12},
                ]
            ],
            "",
            "Weather",
        ]
        for words, sections in (
            # Times are not checked against the wet spell: only clear contradictions are rejected.
            (("Dentist at 09:30 and rain from 15:00", "Good morning."), [weather]),
            (("09:30看牙，15:00下雨", "早上好。"), [weather]),
            (("No rain until 15:00", "Good morning."), [weather]),
            (("下午3点前不下雨", "早上好。"), [weather]),
            (("Rain 15:00–18:00", "Good morning."), [weather]),
            (("两点到五点有雨", "早上好。"), [weather]),
            # Snow showers are snow, not rain.
            (("Snow showers this evening", "Good afternoon."), [snowy_evening]),
            (("今晚有阵雪", "下午好。"), [snowy_evening]),
            (("Warm tomorrow", "Good evening."), [mild]),
            (("明天暖和", "晚上好。"), [mild]),
            (("Cool start, warm afternoon", "Good morning."), [cool_then_warm]),
            (("早上凉，下午暖和", "早上好。"), [cool_then_warm]),
            (("No rain or snow today", "Good morning."), [drizzle]),
            (("今天无雨无雪", "早上好。"), [drizzle]),
            # A negation before or attached to the word: only negated rain and snow are checked.
            (("Rain-free today", "Good morning."), [drizzle]),
            (("No thunderstorms tomorrow", "Good evening."), [dry]),
            (("明天没有雷暴", "晚上好。"), [dry]),
            (("Not sunny tomorrow", "Good evening."), [dry]),
            # Partial sun matches the partly icon.
            (("Partly sunny tomorrow", "Good evening."), [partly]),
            (("明天部分时间有阳光", "晚上好。"), [partly]),
            # A qualifier limits a dry claim before the rain starts.
            (("Dry for now, rain from 15:00", "Good morning."), [weather]),
            (("暂时干爽，15:00起有雨", "早上好。"), [weather]),
            (("Dry until 3pm", "Good morning."), [weather]),
            # A negation stays in its own clause, and a dry part contrasted with a wet one needs no time.
            (("No meetings and rain likely", "Good morning."), [weather]),
            (("不开会且有雨", "早上好。"), [weather]),
            (("白天干爽，夜里记得带伞", "早上好。"), [night_rain]),
            (("Dry today, rain tonight", "Good morning."), [night_rain]),
            (("3点前干爽", "早上好。"), [weather]),
            (
                ("Team check-in at 9:30am, rain from 15:00", "Good morning."),
                [weather, schedule],
            ),
            (("团队例会 9点半，下午3点起有雨", "早上好。"), [weather, schedule]),
            (("Check-in at 09:30, high of 15°", "Hi."), [weather, schedule]),
            # The range inside a card's value counts, not just the hourly chart's figures.
            (("High of 14° today", "Good morning."), [frameless]),
            (("Dry tomorrow, no rain", "Good evening."), [dry]),
            # A task's title is a name: it claims no rain when the weather read failed.
            (("Submit Rain Garden proposal", "Good morning."), [failed, tasks]),
            # A short Chinese title is a name too.
            (("春雪展 09:30", "晚上好。"), [dry, schedule]),
            (("First appointment at 09:30", "Good evening."), [dry, schedule]),
            (("Sunny tomorrow, up to 12°", "Good evening."), [sunny]),
            (("明天晴天适合出门", "晚上好。"), [sunny]),
            (("Dry today", "Good morning."), [drizzle]),
            (("4–12° tomorrow", "Good evening."), [unknown]),
            # A minus sign or dash still names the published temperature.
            (("Down to −4°C tomorrow", "Good evening."), [frozen]),
            (("明天最低 −4 度", "晚上好。"), [frozen]),
            # "No rain" holds only when every hour ahead is dry; "no snow" holds on a rain-only day.
            (("No rain today", "Good morning."), [drizzle]),
            (("今天不下雨", "早上好。"), [drizzle]),
            (("No snow tomorrow", "Good evening."), [likely_rain]),
            (("明天不下雪", "晚上好。"), [likely_rain]),
            (("Cool morning, rain from 15:00", "Good morning."), [weather]),
            (("午后暖和", "早上好。"), [warm]),
            # Keeping warm is advice for a cold day, not a warm claim.
            (("Down to −4°C tomorrow", "Good evening, 注意保暖."), [frozen]),
            (("明天最低 −4 度，注意保暖", "晚上好。"), [frozen]),
            (("Down to −4°C, keep warm", "Good evening."), [frozen]),
        ):
            with self.subTest(words=words):
                headline(words, sections)
        # Written last, the headline must not cite a read that failed or weather the cards contradict.
        for words, sections in (
            (("Rain from 15:00", "Good morning."), [failed, schedule]),
            (("Check-in at 9:30", "Morning, it is 20° out."), [weather, schedule]),
            (("Snow tomorrow", "Good evening."), [dry]),
            (("明天下雪", "晚上好。"), [dry]),
            (("Rain Garden proposal, and rain at noon", "Hi."), [failed, tasks]),
            # Each weather word needs the card's data, whatever the card's wording says.
            (("Rain likely today", "Good morning."), [drizzle]),
            (("今天可能下雨", "早上好。"), [drizzle]),
            (("Sunny tomorrow", "Good evening."), [dry]),
            (("明天晴天适合出门", "晚上好。"), [dry]),
            # Both ends of a range are named temperatures.
            (("25–12° tomorrow", "Good evening."), [dry]),
            (("明天 25 到 12 度", "晚上好。"), [dry]),
            (("No rain today", "Good morning."), [weather]),
            (("今天不下雨", "早上好。"), [weather]),
            # A number that isn't a time doesn't qualify a claim, nor does a time in another clause.
            (("No rain today and a high of 15°", "Good morning."), [weather]),
            (("今天无雨且最高15度", "早上好。"), [weather]),
            (("Dry today, dentist at 09:30", "Good morning."), [weather]),
            (("今天干爽，09:30看牙", "早上好。"), [weather]),
            (("Rain-free today", "Good morning."), [weather]),
            (("No meetings and rain likely", "Good morning."), [drizzle]),
            (("不开会且有雨", "早上好。"), [drizzle]),
            # Every weather word counts when no card was published.
            (("Sunshine all day", "Good morning."), [failed]),
            (("阳光明媚", "早上好。"), [failed]),
            (("Partly sunny tomorrow", "Good evening."), [dry]),
            (("明天部分时间有阳光", "晚上好。"), [dry]),
            (("Sunny tomorrow", "Good evening."), [partly]),
            # "No rain or snow" and 无雨无雪 claim both.
            (("No rain or snow today", "Good afternoon."), [snowy_evening]),
            (("今天无雨无雪", "下午好。"), [snowy_evening]),
            (("Rain this evening", "Good afternoon."), [snowy_evening]),
            (("Stormy tomorrow", "Good evening."), [dry]),
            (("Cool morning", "Good morning."), [failed]),
            (("午后暖和", "早上好。"), [failed]),
            (("Warm afternoon", "Good morning."), [weather]),
            (("Warm tomorrow", "Good evening."), [frozen]),
            (("明天暖和", "晚上好。"), [frozen]),
        ):
            with self.subTest(words=words), self.assertRaises(ValueError):
                headline(words, sections)

    def test_second_rejection_fallback_allows_time_only_when_the_title_is_too_long(
        self,
    ):
        from goodmorning.briefings.briefing_guides import TEXT

        title = "Quarterly planning review with the regional partners and the board"
        sections = [
            [
                "schedule",
                [["events", [["a" * 16, 1, "2026-10-14", "09:30", title, "", ""]]]],
                "",
                "Schedule",
            ]
        ]
        for language, fallback in (
            ("en", "First appointment at 09:30"),
            ("zh-CN", "首个约定 09:30"),
        ):
            with self.assertRaises(ValueError):
                native.headline(f"{title} 09:30", language)
            native.headline(fallback, language)
            native.headline_facts(
                {"greeting": fallback, "opening": "Hi.", "sections": sections}
            )
            for key in ("finish", "finish_gm"):
                self.assertIn(fallback, TEXT[language][key])

    def test_headlines_with_dashes_and_every_citation_are_preserved(self):
        doc = document()
        news = doc["sections"][1][1][0]
        news[2][0] = [
            "**Research — with a dash**",
            "Facts — not punctuation-defined metadata.",
            [
                ["Source one", "https://example.org/a?x=1&y=2"],
                ["Source two", "https://example.org/b#evidence"],
            ],
        ]
        page = web.edition(doc, DATE, "gm", {"gm": True})
        self.assertIn('<h3 class="s-head">**Research — with a dash**</h3>', page)
        self.assertIn("Facts — not punctuation-defined metadata.", page)
        for label, url in news[2][0][2]:
            self.assertIn(label, page)
            self.assertIn(url.replace("&", "&amp;"), page)
        self.assertEqual(
            native.news_urls(doc)[:2],
            ["https://example.org/a?x=1&y=2", "https://example.org/b#evidence"],
        )

    def test_translated_headings_do_not_control_components_or_flags(self):
        doc = document()
        doc["lang"] = "zh-CN"
        for section in doc["sections"]:
            section.append("今日安排")
        weather = doc["sections"][0][1][0][1]
        for row, label in zip(weather, ["气温", "降水", "空气质量"]):
            row.append(label)
        doc["sections"][1][1][0][1] = "国内"
        doc["sections"][1][1][0].append("CN")
        agenda = doc["sections"][2][1][1]
        agenda.append(["日期", "时间", "活动", "地点", "准备"])
        page = web.edition(doc, DATE, "gm", {"gm": True})
        for value in (
            'lang="zh-CN"',
            "weather-tile",
            "agenda-event",
            "country-flag",
            "气温",
            "地点",
            "准备",
        ):
            self.assertIn(value, page)

    def weather_frame(self, start="2034-03-17T06:00", past=1, air=30):
        return {
            "start": start,
            "past": past,
            "hours": [[10 + h / 4, 80 if h >= 15 else 5, air] for h in range(18)],
            "sun": [["sunrise", 1.6], ["sunset", 11.88]],
            "night": [[0, 1.6], [11.88, 18]],
            "snow": False,
            "links": {
                "forecast": "https://open-meteo.com/en/docs?latitude=1#api_response",
                "air": "https://open-meteo.com/en/docs/air-quality-api?latitude=1#api_response",
            },
        }

    def test_evening_outlook_card_is_worded_by_the_page_in_its_language(self):
        card = [
            "outlook",
            -2,
            9,
            "rain",
            ["from", "rain", "21:00"],
            "much-cooler",
            "ice",
            [
                ["warm-coat"],
                ["layers"],
                ["umbrella-after", "21:00"],
                ["waterproof-shoes"],
            ],
        ]
        doc = {
            "v": 2,
            "greeting": "Evening.",
            "opening": "Tomorrow.",
            "sections": [
                ["weather", [card], "Hang your coat by the door.", "Weather tomorrow"]
            ],
        }
        self.assertEqual(native.parse(native.encode(doc)), doc)
        from goodmorning.web import language as ui

        for language, words in (
            (
                "en",
                (
                    "−2°–9°",
                    "Dry until about 21:00, then rain",
                    "Much cooler than today",
                    "watch for icy paths",
                    "Get ready tonight",
                    "Umbrella if you&#x27;re out after 21:00",
                ),
            ),
            (
                "zh-CN",
                (
                    "大约 21:00 前无雨，之后可能下雨",
                    "比今天凉不少",
                    "小心路面结冰",
                    "今晚先备好",
                    "21:00 后还出门就带伞",
                ),
            ),
        ):
            token = ui.CURRENT.set(language)
            try:
                page = web.edition(doc, DATE, "gn", {"gn": True})
            finally:
                ui.CURRENT.reset(token)
            for value in words:
                self.assertIn(value, page)
            self.assertNotIn(
                "Hang your coat by the door.", page
            )  # Notes are no longer shown (#372).
            # Without hours, a rain chance or a weather code, the card keeps its range and says rain is unknown.
            unknown = card[:4] + [["unknown"]] + card[5:]
            token = ui.CURRENT.set(language)
            try:
                native.validate({**doc, "sections": [["weather", [unknown]]]})
                page = web.edition(
                    {**doc, "sections": [["weather", [unknown]]]},
                    DATE,
                    "gn",
                    {"gn": True},
                )
            finally:
                ui.CURRENT.reset(token)
            self.assertIn({"en": "Rain unknown", "zh-CN": "降雨不确定"}[language], page)
        for broken, reason in (
            (["outlook"], "weather read supplies"),
            (card[:7] + [[["umbrella-after"]]], "invalid outlook item"),
            (card[:4] + [["from", "rain", "25:00"]] + card[5:], "invalid outlook sky"),
        ):
            with self.assertRaisesRegex(ValueError, reason):
                native.validate({**doc, "sections": [["weather", [broken]]]})
        with self.assertRaisesRegex(ValueError, "stands alone"):
            native.validate(
                {**doc, "sections": [["weather", [card, ["p", "Also rainy."]]]]}
            )

    def test_glance_bands_strips_and_stories_the_page_can_balance(self):
        """Weather with its chart spans the page, a one-line section is a strip, the chart shows degree ticks on
        the y-axis without night shading, and only stories Show all can bring back may be hidden to even the
        columns (#426)."""
        doc = document()
        doc["sections"][0][1][0].append(self.weather_frame())
        doc["sections"].append(["schedule", [["p", "No saved appointments today."]]])
        doc["sections"].append(["notes", [["p", "A long note. " * 20]]])
        page = web.edition(native.parse(native.encode(doc)), DATE, "gm", {"gm": True})
        band = page.split('<div class="glance-band">', 1)[1].split(
            '<div class="glance-strips">', 1
        )
        self.assertIn('class="briefing-section weather', band[0])
        strips = band[1].split('<div class="glance-row">', 1)[0]
        self.assertIn("No saved appointments today.", strips)
        self.assertNotIn("A long note.", strips)
        self.assertNotIn("wx-night", page)
        self.assertNotIn("wx-values", page)
        self.assertIn('class="wx-yaxis showers"', page)
        self.assertEqual(
            re.findall(r'<span class="wx-ytick [^"]+">([^<]+)</span>', page),
            ["14°", "12°", "10°"],
        )
        self.assertEqual(page.count('class="wx-grid"'), 3)
        stories = lambda count: [
            [
                "news",
                "World",
                [
                    [f"Headline {n}", "", [["Source", f"https://example.com/{n}"]]]
                    for n in range(count)
                ],
            ]
        ]
        preview = glance.news(stories(10), {}).split('<details class="news-all">', 1)[0]
        self.assertEqual(preview.count('class="story"'), 10)
        self.assertEqual(preview.count(" hidden>"), 6)  # four show by default
        # One list and one toggle at its end, which counts what Hide hides (#430).
        self.assertNotIn("news-group", glance.news(stories(10), {}))
        self.assertIn(">Hide 6 stories<", glance.news(stories(10), {}))
        four = glance.news(stories(4), {})
        self.assertNotIn(" hidden>", four)

    def test_weather_frame_charts_the_hours_ahead_with_sources(self):
        doc = document()
        weather = doc["sections"][0][1][0]
        weather.append(self.weather_frame())
        page = web.edition(native.parse(native.encode(doc)), DATE, "gm", {"gm": True})
        # Three numbers with their status lines, one combined chart, the sources; AQI leads with its word.
        for value in (
            '<b class="wx-big">80%</b>',
            "From 21:00",
            "Today&#x27;s high · low 10°",
            'data-ui-text="Good">Good</bdi></b><span class="wx-status">30</span>',
            "07:36",
            "17:53",
            "wx-chart combined",
            'href="https://open-meteo.com/en/docs?latitude=1#api_response"',
            'aria-label="Source: CAMS"',
        ):
            self.assertIn(value, page)
        self.assertEqual(page.count("<figure"), 1)  # AQI is never a chart.
        # Each tile opens with a decorative icon: a thermometer, rain on a wet day, a leaf and the AQI level's dot.
        labels = re.findall(r'<span class="wx-label">(.*?)</span><b', page)
        self.assertEqual(len(labels), 3, labels)
        for label, symbol in zip(labels, ("thermometer", "rain", "leaf")):
            self.assertIn(layout.ICONS[symbol], label)
            self.assertIn('aria-hidden="true"', label)
        self.assertIn('data-ui-text="Precipitation">Precipitation', labels[1])
        self.assertIn('class="aqi-dot aqi-0" aria-hidden="true"', labels[2])
        # A dry day shows a sun instead.
        dry = self.weather_frame()
        for hour in dry["hours"]:
            hour[1] = 5
        weather[2] = dry
        dry_page = web.edition(
            native.parse(native.encode(doc)), DATE, "gm", {"gm": True}
        )
        rain_label = re.findall(r'<span class="wx-label">(.*?)</span><b', dry_page)[1]
        self.assertIn(layout.ICONS["sun"], rain_label)
        self.assertIn(">Dry</bdi>", dry_page)
        weather[2] = self.weather_frame()
        self.assertNotIn(
            "style=", page.split("wx-stats", 1)[1].split("</section>", 1)[0]
        )  # The page CSP blocks inline styles.
        # The large number is the high; the line under it says so.
        from goodmorning.web import language as ui

        token = ui.CURRENT.set("zh-CN")
        try:
            page = web.edition(
                native.parse(native.encode(doc)), DATE, "gm", {"gm": True}
            )
            self.assertIn("今日最高 · 最低 10°", page)
            self.assertIn(">降水</bdi>", page)
        finally:
            ui.CURRENT.reset(token)
        weather[2] = self.weather_frame(start="2034-03-17T18:00", past=5, air=None)
        page = web.edition(native.parse(native.encode(doc)), DATE, "gm", {"gm": True})
        for value in ("From 09:00", "19:36", '<b class="wx-big">–</b>', "Unavailable"):
            self.assertIn(value, page)
        self.assertNotIn("Source: CAMS", page)
        # Only the last hour ahead: the numbers come from that hour alone.
        weather[2] = self.weather_frame(past=17)
        page = web.edition(native.parse(native.encode(doc)), DATE, "gm", {"gm": True})
        for value in (
            '<b class="wx-big">14°</b>',
            "Today&#x27;s high · low 14°",
            "All day",
        ):
            self.assertIn(value, page)
        # A frame read after its last hour (past == 18, never saved but possible in a stale read) still uses that hour.
        from goodmorning.web import language as ui

        late = self.weather_frame(past=18, air=120)
        self.assertEqual(
            native.weather_summary("temperature", late, ui.text),
            ("14°", "Today's high · low 14°"),
        )
        self.assertEqual(
            native.weather_summary("precipitation", late, ui.text)[0], "Rain likely"
        )
        self.assertEqual(
            native.AQI_LEVELS[native.aqi_level(late)][1],
            "Unhealthy for sensitive groups",
        )

    def test_weather_frame_renders_live_station_air_now_with_goodair_attribution(self):
        from goodmorning.web import language as ui

        doc = document()
        frame = self.weather_frame(air=None)
        frame["air_now"] = {"us": 77, "cn": 34}
        frame["links"]["air"] = "https://goodairapp.com/air-quality/china/shanghai/"
        frame["as_of"] = {"forecast": ["08:50", False], "air": ["08:00", False]}
        doc["sections"][0][1][0].append(frame)
        parsed = native.parse(native.encode(doc))
        page = web.edition(parsed, DATE, "gm", {"gm": True})
        for expected in (
            'data-ui-text="Moderate">Moderate</bdi>',
            '<span class="wx-aqi-scales"><span class="wx-aqi-pair"><bdi lang="en" data-ui-text="US 77">US 77</bdi></span><span class="wx-aqi-sep" aria-hidden="true"> · </span><span class="wx-aqi-pair"><bdi lang="en" data-ui-text="CN 34">CN 34</bdi></span></span>',
            'href="https://goodairapp.com/air-quality/china/shanghai/"',
            'aria-label="Source: Good Air · 08:00"',
            'class="aqi-dot aqi-1" aria-hidden="true"',
        ):
            self.assertIn(expected, page)
        self.assertNotIn(
            "style=", page.split("wx-stats", 1)[1].split("</section>", 1)[0]
        )
        self.assertEqual(
            native.weather_summary("air", frame, ui.text),
            ("Moderate", "US AQI 77 · China AQI 34"),
        )
        token = ui.CURRENT.set("zh-CN")
        try:
            zh_page = web.edition(parsed, DATE, "gm", {"gm": True})
            self.assertIn(
                '<span class="wx-aqi-pair"><bdi lang="zh-CN" data-ui-text="US 77">美标 77</bdi></span>'
                '<span class="wx-aqi-sep" aria-hidden="true"> · </span>'
                '<span class="wx-aqi-pair"><bdi lang="zh-CN" data-ui-text="CN 34">国标 34</bdi></span>',
                zh_page,
            )
            self.assertIn("来源：Good Air · 08:00", zh_page)
            self.assertNotIn(
                "style=", zh_page.split("wx-stats", 1)[1].split("</section>", 1)[0]
            )
        finally:
            ui.CURRENT.reset(token)
        # Reject invalid air_now shapes.
        bad = self.weather_frame(air=None)
        bad["air_now"] = {"us": -1}
        with self.assertRaises(ValueError):
            native.weather_frame(bad, "test.frame")

    def test_cma_enriched_dry_frame_stays_consistent_with_headline_facts(self):
        from goodmorning import weather as wx

        frame = self.weather_frame(air=None)
        for hour in frame["hours"]:
            hour[1] = 35  # Dry hourly frame (< 50%), even if CMA daily mentions rain.
        out = {
            "city": "上海",
            "date": "2034-03-17",
            "timezone": "Asia/Shanghai",
            "time": "2034-03-17T08:00",
            "temp_c": 20.0,
            "temp_min_c": 10.0,
            "temp_max_c": 14.0,
            "rain": "no",
            "snow": False,
            "condition": "clear",
            "daily_condition": "clear",
            "advice": "",
            "provider": "open-meteo",
            "hourly": {"time": [], "temp": [], "prob": []},
            "cache_state": "live",
            "aqi": None,
            "aqi_source": "off",
            "warnings": [],
        }
        cma = {
            "station_id": "58367",
            "station_name": "徐家汇",
            "url": "https://weather.cma.cn/web/weather/58367.html",
            "date": "2034-03-17",
            "timezone": "Asia/Shanghai",
            "time": "2034-03-17T07:45",
            "temp_c": 12.0,
            "daily": [
                {
                    "date": "2034-03-17",
                    "low": 9.0,
                    "high": 15.0,
                    "day_wmo": 61,
                    "night_wmo": 2,
                    "wmo": 61,
                    "day_text": "小雨",
                    "night_text": "阴",
                    "rain": True,
                    "snow": False,
                    "storm": False,
                }
            ],
            "alarms": [],
        }
        wx.apply_cma(out, cma)
        wx.apply_frame(out, frame)
        self.assertEqual(out["rain"], "no")
        self.assertNotIn("umbrella", out["advice"])
        self.assertIn("dry (rain chance up to 35%)", wx.brief(out))
        doc = document()
        doc["opening"] = "Dry day ahead in Shanghai, up to 14°C."
        doc["sections"][0][1][0].append(frame)
        native.headline_facts(doc)
        doc["opening"] = "Rain expected today, bring an umbrella."
        with self.assertRaises(ValueError):
            native.headline_facts(doc)

    def test_code_writes_morning_card_values_and_their_times(self):
        from goodmorning.web import language as ui

        say = lambda words, **fill: ui.text(words, lang="zh-CN", **fill)
        frame = self.weather_frame()
        read = {"frame": frame, "temp_c": 10, "aqi": {"us_aqi": 30}}
        self.assertEqual(
            native.weather_values(read, ui.text)["precipitation"],
            "Dry until 21:00 – Then rain likely · up to 80%",
        )
        # Without hourly data the read's own figures stand; missing AQI is unavailable, never good air.
        bare = {
            "temp_c": 9.6,
            "temp_min_c": 9.3,
            "temp_max_c": 10.7,
            "rain": "yes",
            "snow": False,
            "precip_prob_pct": 51,
            "aqi": None,
        }
        self.assertEqual(
            native.weather_values(bare, say),
            {
                "temperature": "9.6°C (9.3–10.7°C)",
                "precipitation": "51% – 可能下雨",
                "warning": None,
                "air": ui.text("Unavailable", lang="zh-CN"),
            },
        )
        self.assertEqual(
            native.weather_values({**bare, "aqi": {"us_aqi": 120}}, ui.text)["air"],
            "120 – Unhealthy for sensitive groups",
        )
        doc = document()
        doc["sections"][0][1][0].append(
            {**frame, "as_of": {"forecast": ["07:00", True], "air": None}}
        )
        page = web.edition(native.parse(native.encode(doc)), DATE, "gm", {"gm": True})
        self.assertIn("Couldn&#x27;t refresh · as of 07:00", page)
        self.assertEqual(page.count('class="stale"'), 1)  # The air read had no time.
        with self.assertRaises(ValueError):
            doc["sections"][0][1][0][2]["as_of"] = {
                "forecast": ["7am", False],
                "air": None,
            }
            native.parse(json.dumps(doc))

    def test_invalid_weather_frames_are_rejected(self):
        for change in (
            {"start": "2034-03-17T07:00"},
            {"past": 18},
            {"hours": [[10, 5, 30]] * 17},
            {"hours": [[10, 101, 30]] * 18},
            {"hours": [[10, 5, 30]] * 17 + [[10, 5, None]]},
            {"sun": [["moonrise", 1]]},
            {"night": [[0, 19]]},
            {"snow": "no"},
            {
                "links": {
                    "forecast": "javascript:alert(1)",
                    "air": "https://example.org",
                }
            },
            {"extra": 1},
        ):
            doc = document()
            doc["sections"][0][1][0].append({**self.weather_frame(), **change})
            with self.subTest(change=change), self.assertRaises(ValueError):
                native.parse(json.dumps(doc))

    def test_same_section_type_sections_keep_their_own_place(self):
        doc = {
            "v": 1,
            "greeting": "Hello.",
            "opening": "Keep both contexts.",
            "sections": [
                ["notes", [["p", "First context."]], "First note.", "First"],
                ["notes", [["p", "Second context."]], "Second note.", "Second"],
            ],
        }
        page = web.edition(doc, DATE, "gm", {"gm": True})
        # Notes are no longer shown (#372); both sections keep their own place.
        self.assertNotIn("First note.", page)
        self.assertEqual(
            (page.count('id="section-1"'), page.count('id="section-2"')), (1, 1)
        )

    def test_done_is_distinct_from_partial_and_blocked(self):
        doc = document("gn")
        doc["sections"][-1][1] = [
            [
                "tasks",
                [
                    [status, status + " task", "Outcome retained."]
                    for status in ("open", "done", "partial", "blocked")
                ],
            ]
        ]
        page = web.edition(doc, DATE, "gn", {"gn": True})
        self.assertEqual(page.count(' aria-label="Completed"'), 1)
        self.assertEqual(page.count(' aria-label="Not completed"'), 3)
        self.assertIn("Partial", page)
        self.assertIn("Blocked", page)

    def test_all_rendered_strings_are_inert_and_internal_ids_hidden_but_link_targets_kept(
        self,
    ):
        doc = {
            "v": 1,
            "greeting": "Hello <script>bad</script>.",
            "opening": "No executable markup.",
            "sections": [
                [
                    "notes",
                    [
                        [
                            "p",
                            "literal ## heading\n<script>alert(1)</script> ib_"
                            + "a" * 24,
                            [
                                [
                                    "<img src=x onerror=bad>",
                                    "https://example.org/?a=%22&b=%3Cscript%3E",
                                ],
                                ["Source", "https://example.org/ib_" + "a" * 24],
                            ],
                        ],
                        [
                            "list",
                            ["Keep this warning.", "Nested-like text is literal."],
                        ],
                        ["table", ["Outcome"], [["<iframe>unsafe</iframe>"]]],
                    ],
                    "Separate note.",
                    'Quoted " heading ses_fixture',
                ]
            ],
            "closing": "Good night <b>literal</b>.",
        }
        page = web.edition(doc, DATE, "gn", {"gn": True})
        for tag in (
            "<script>bad",
            "<script>alert",
            "<img src=x",
            "<iframe>",
            "<b>literal",
        ):
            self.assertNotIn(tag, page)
        self.assertIn("&lt;script&gt;alert", page)
        self.assertNotIn(" ib_" + "a" * 24, page)
        self.assertIn('href="https://example.org/ib_' + "a" * 24 + '"', page)
        self.assertNotIn("ses_fixture", page)
        self.assertNotIn(
            "Good night", page
        )  # The closing line is no longer shown (#372).

    def test_invalid_or_unknown_formats_never_silently_drop_content(self):
        bad = []
        base = document()
        for key, value in [
            ("v", 2),
            ("v", True),
            ("sections", []),
            ("greeting", 12),
            ("greeting", "\ud800"),
            ("lang", 'en" onclick="bad'),
            ("extra", "unrendered"),
        ]:
            changed = copy.deepcopy(base)
            changed[key] = value
            bad.append(changed)
        for value in (
            [["unknown", "Hidden"]],
            [["p", "x", []]],
            [["table", ["One"], [["too", "many"]]]],
            [["tasks", [["complete", "Task", "Not confirmed"]]]],
            [["weather", [["air", "31", "Good"], ["temperature", "1°C", "Cold"]]]],
            [["weather", [["air", "31", "Good"], ["air", "30", "Duplicate"]]]],
            [["news", "AI", [["Headline", "Summary", []]]]],
            [["agenda", [["", "", "", "", ""]]]],
        ):
            changed = copy.deepcopy(base)
            changed["sections"][0][1] = value
            bad.append(changed)
        for changed in bad:
            with self.subTest(changed=str(changed)[:80]), self.assertRaises(ValueError):
                native.parse(json.dumps(changed))
        for raw in (
            '{"v":1,"v":1}',
            '{"v":NaN}',
            "[1,2,3]",
            "{broken",
            "[" * 2000 + "]" * 2000,
        ):
            with self.assertRaises(ValueError):
                native.parse(raw)

    def test_unsafe_source_schemes_and_malformed_urls_are_rejected(self):
        for url in (
            "javascript:alert(1)",
            "data:text/html,unsafe",
            "file:///private",
            "//example.org/story",
            "https://[broken",
            "https://user:pass@example.org/",
            "https://example.org:bad/",
            "https://example.org/\nattack",
            "https://example.org\\evil/",
        ):
            doc = document()
            doc["sections"][1][1][0][2][0][2][0][1] = url
            with self.subTest(url=url), self.assertRaises(ValueError):
                native.parse(json.dumps(doc))

    def test_size_limits_reject_instead_of_truncating(self):
        doc = document()
        doc["opening"] = "x" * 351
        with self.assertRaises(ValueError):
            native.parse(json.dumps(doc))
        # Warm, richer single-line openings up to 280 EN / 140 ZH pass native.hello().
        warm_en = (
            "Morning, Seb! Cool air outside and no saved appointments today — "
            "grab a warm jacket if you head out and take it easy on outdoor runs."
        )
        warm_zh = "早呀，Seb！今天没有排满的约定，不过外面凉又有点雾霾，出门记得添件外套、戴好口罩哦。"
        native.hello(warm_en, "en")
        native.hello(warm_zh, "zh-CN")
        with self.assertRaises(ValueError):
            native.hello("x" * 281, "en")
        with self.assertRaises(ValueError):
            native.hello("字" * 141, "zh-CN")
        native.section_note("Short grounded comment.", "en", "tasks")
        native.section_note("一句贴心的短评。", "zh-CN", "weather")
        with self.assertRaises(ValueError):
            native.section_note("x" * 201, "en", "tasks")
        with self.assertRaises(ValueError):
            native.section_note("字" * 101, "zh-CN", "tasks")
        with self.assertRaises(ValueError):
            native.section_note("Line one\nLine two", "en", "tasks")
        cold_wx = [
            "weather",
            [
                [
                    "weather",
                    [
                        [
                            "temperature",
                            "3–11°C",
                            "Wear a coat",
                            "Open-Meteo",
                            "https://open-meteo.com",
                            "07:00",
                            False,
                        ],
                        [
                            "precipitation",
                            "Dry",
                            "No rain",
                            "Open-Meteo",
                            "https://open-meteo.com",
                            "07:00",
                            False,
                        ],
                    ],
                ]
            ],
            "",
            "Weather",
        ]
        for safe_opening in (
            "Morning! Grab a warm coat and warm jacket today.",
            "Warm wishes for a calm Tuesday; stay warm indoors.",
            "早呀，今天穿暖和点、搭件暖和的外套，喝杯热水暖暖。",
            "暖心的提醒：出门注意保暖，也记得戴口罩。",
        ):
            cold_doc = {
                "v": 2,
                "greeting": "Cold dry morning",
                "opening": safe_opening,
                "sections": [cold_wx],
                "lang": "zh-CN"
                if any("\u4e00" <= c <= "\u9fff" for c in safe_opening)
                else "en",
            }
            native.headline_facts(cold_doc)
        # Actual outdoor warmth claims on a 3–11°C day still reject.
        for bad_opening in ("Enjoy a warm afternoon outside.", "今天下午暖和。"):
            bad_doc = {
                "v": 2,
                "greeting": "Cold dry morning",
                "opening": bad_opening,
                "sections": [cold_wx],
                "lang": "zh-CN" if "暖和" in bad_opening else "en",
            }
            with self.subTest(bad_opening=bad_opening), self.assertRaises(ValueError):
                native.headline_facts(bad_doc)
        # Morning weather cards (no outlook block) allow "sunny" / "晴朗".
        native.headline_facts(
            {
                "v": 2,
                "greeting": "全天晴朗3–11°C",
                "opening": "早上好！",
                "sections": [cold_wx],
                "lang": "zh-CN",
            }
        )
        with self.assertRaises(ValueError):
            native.parse(" " * 150001)
        doc = document()
        with patch.object(native, "MAX_BYTES", len(native.encode(doc).encode()) - 1):
            # A minified input may fit exactly, while the canonical newline does not.
            source = json.dumps(doc, ensure_ascii=False, separators=(",", ":"))
            native.parse(source)
            with self.assertRaises(ValueError):
                native.encode(doc)


class SaveAndViewTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        (self.root / "daily").mkdir()
        (self.root / "profile.md").write_text("timezone: Europe/London\n")

    def save(self, doc, kind="gm", *extra):
        out = io.StringIO()
        with (
            patch.object(sys, "stdin", io.StringIO(json.dumps(doc))),
            contextlib.redirect_stdout(out),
        ):
            code = state.main(
                [
                    "--secretary-dir",
                    str(self.root),
                    "--today",
                    DATE,
                    "--mark-" + kind,
                    "--session",
                    "ses_fixture",
                    "--answer-stdin",
                    "--json",
                    *extra,
                ]
            )
        return code, json.loads(out.getvalue())

    def app(self):
        return BrowserApp(self.root, now=lambda: datetime(2034, 3, 17, 12, tzinfo=UTC))

    def test_save_writes_one_canonical_briefing_and_reuses_state_pipeline(self):
        (self.root / "daily" / f"{DATE}.md").write_text(
            "# Existing daily work\n\n## must-do\n- [ ] Preserve me\n"
        )
        doc = document()
        code, receipt = self.save(doc)
        self.assertEqual(code, 0)
        self.assertEqual(receipt["answer_file"], f"daily/{DATE}.gm.json")
        self.assertTrue(receipt["ran"])
        saved = self.root / receipt["answer_file"]
        self.assertEqual(json.loads(saved.read_text()), doc)
        self.assertEqual(saved.stat().st_mode & 0o777, 0o600)
        self.assertFalse((self.root / "daily" / f"{DATE}.gm.md").exists())
        self.assertFalse(
            (self.root / "daily" / f"{DATE}.gm.presentation.json").exists()
        )
        self.assertIn("Preserve me", (self.root / "daily" / f"{DATE}.md").read_text())
        page = self.app().page(DATE, "gm", True).decode()
        self.assertNotIn('class="briefing-tools"', page)
        self.assertFalse((self.root / "browser").exists())
        self.assertEqual(self.save(doc)[1]["error"], "already_ran")

    def test_streamed_agenda_uses_the_same_pinned_day_headings(self):
        from goodmorning.web import language as ui

        app = self.app()
        identifier = "a" * 32
        app.jobs[DATE + ".gn"] = {
            "id": identifier,
            "date": DATE,
            "kind": "gn",
            "state": "running",
        }
        doc = {
            "v": 1,
            "greeting": "Hello",
            "opening": "Tomorrow",
            "sections": [
                [
                    "schedule",
                    [
                        [
                            "agenda",
                            [
                                [
                                    "2034-03-18",
                                    "09:00",
                                    "Preserved event",
                                    "Place",
                                    "Preparation",
                                ]
                            ],
                        ]
                    ],
                ]
            ],
        }
        (app.job_dir / (identifier + ".preview.json")).write_text(
            json.dumps(
                {
                    "plan": [["schedule", "Schedule"]],
                    "outcomes": ["ready"],
                    "document": doc,
                }
            )
        )
        token = ui.CURRENT.set("zh-CN")
        try:
            page = app.preview(identifier)["changes"][0]["html"]
        finally:
            ui.CURRENT.reset(token)
        self.assertIn(">明天</bdi>", page)
        self.assertIn("Preserved event", page)

    def test_validation_failure_does_not_save_or_mark(self):
        doc = document()
        doc["v"] = 999
        code, result = self.save(doc)
        self.assertEqual(code, 2)
        self.assertEqual(result["error"], "briefing_invalid")
        self.assertIn("v:", result["next"])
        self.assertEqual(list((self.root / "daily").iterdir()), [])
        self.assertFalse((self.root / "state.json").exists())

    def test_duplicate_task_save_rejects_before_any_record_writes_for_both_editions(
        self,
    ):
        doc = {
            "v": 1,
            "greeting": "Hello.",
            "opening": "Current work.",
            "sections": [
                ["must-do", [["tasks", [["open", "Project: next step", ""]]]]],
                ["nice-to-do", [["tasks", [["open", "Project: next step", ""]]]]],
            ],
        }
        for kind in ("gm", "gn"):
            code, result = self.save(doc, kind)
            self.assertEqual(code, 2)
            self.assertEqual(result["error"], "briefing_invalid")
            self.assertIn("duplicate task card", result["next"])
            self.assertEqual(list((self.root / "daily").iterdir()), [])
            self.assertFalse((self.root / "state.json").exists())

    def test_json_escapes_cannot_hide_boilerplate_from_the_existing_lint(self):
        doc = document()
        doc["opening"] = "Weather retrieval returned\nno warnings."
        code, result = self.save(doc)
        self.assertEqual(code, 2)
        self.assertEqual(result["error"], "answer_noncritical_boilerplate")
        self.assertEqual(list((self.root / "daily").iterdir()), [])

    def test_unrelated_text_is_ignored_and_preserved_even_with_force(self):
        old = self.root / "daily" / f"{DATE}.gm.md"
        old.write_text("Legacy source.")
        code, result = self.save(document(), "gm", "--force")
        self.assertEqual(code, 0)
        self.assertEqual(old.read_text(), "Legacy source.")
        self.assertTrue(old.with_suffix(".json").exists())

    def test_native_json_is_readable_without_markdown_installed(self):
        self.save(document())
        with patch.dict(sys.modules, {"markdown": None}):
            files = web.build(self.root, DATE, include_assets=False)
            self.assertIn("gm.html", files)
            self.assertIn("gm.json", files)
            self.assertNotIn("gm.md", files)

    def test_text_editions_are_ignored_and_native_cache_refreshes(self):
        self.save(document())
        (self.root / "daily" / f"{DATE}.gn.md").write_text(
            "Good evening.\n\n## Today\nAn old snapshot.\n"
        )
        files = web.build(self.root, DATE, include_assets=False)
        self.assertTrue({"gm.html", "gm.json"} <= files.keys())
        self.assertNotIn("gn.html", files)
        app = self.app()
        self.assertNotIn("An old snapshot.", app.page(DATE, "gn", True).decode())
        path = self.root / "daily" / f"{DATE}.gm.json"
        changed = document()
        changed["greeting"] = "Changed greeting."
        path.write_text(native.encode(changed))
        self.assertIn("Changed greeting.", app.page(DATE, "gm", True).decode())

    def test_invalid_native_source_never_falls_back_to_legacy(self):
        (self.root / "daily" / f"{DATE}.gm.json").write_text("{broken")
        (self.root / "daily" / f"{DATE}.gm.md").write_text("Stale old snapshot.")
        with self.assertRaises(ValueError):
            self.app().page(DATE, "gm", True)

    def test_rebuild_recognizes_json_pointer(self):
        self.save(document())
        rebuilt = state.rebuild_index(str(self.root), state.blank_state(), DATE)
        self.assertEqual(
            rebuilt["days"][DATE]["gm"]["answer_file"], f"daily/{DATE}.gm.json"
        )
        self.assertNotIn("unsafe_answer_pointer", rebuilt["warnings"])

    def test_generated_invalid_json_is_not_reported_ready(self):
        chamber = FakeChamber().idle()
        app = BrowserApp(
            self.root, chamber, now=lambda: datetime(2034, 3, 17, 12, tzinfo=UTC)
        )
        job = {
            "id": "a" * 32,
            "date": DATE,
            "kind": "gm",
            "state": "running",
            "session": "ses_fixture",
        }
        app.jobs[DATE + ".gm"] = job
        source = self.root / "daily" / f"{DATE}.gm.json"
        source.write_text('{"v":999}')
        self.assertEqual(app.status(job["id"])["state"], "stopped")
        self.assertEqual(source.read_text(), '{"v":999}')
        source.write_text(native.encode(document()))
        self.assertEqual(app.status(job["id"])["state"], "ready")

    def test_native_source_symlink_is_refused(self):
        (self.root / "daily" / f"{DATE}.gm.json").symlink_to(self.root / "profile.md")
        with self.assertRaises(ValueError):
            self.app().page(DATE, "gm", True)

    @unittest.skipUnless(importlib.util.find_spec("PIL"), "Optional Pillow dependency")
    def test_native_news_reuses_cached_publisher_images_without_provider_access(self):
        from PIL import Image

        from goodmorning.briefings import briefing_images

        data = io.BytesIO()
        Image.new("RGB", (640, 360), "navy").save(data, format="WEBP")
        payload = data.getvalue()
        digest = hashlib.sha256(payload).hexdigest()
        pool = self.root / "browser-images" / "objects"
        pool.mkdir(parents=True)
        (pool / (digest + ".webp")).write_bytes(payload)
        doc = document()
        url = doc["sections"][1][1][0][2][0][2][0][1]
        directory = pool.parent / DATE
        directory.mkdir()
        (directory / "manifest.json").write_text(
            json.dumps(
                {
                    url: {
                        "status": "cached",
                        "file": digest + ".webp",
                        "sha256": digest,
                        "alt": "Cached publisher preview",
                    }
                }
            )
        )
        self.save(doc)
        with patch.object(
            briefing_images,
            "fetch_public",
            side_effect=AssertionError("Page visits must never fetch"),
        ):
            page = self.app().page(DATE, "gm", False).decode()
        self.assertIn('src="/media/' + digest + '.webp"', page)
        self.assertIn('srcset="/media/thumb-v1/' + digest + ".webp", page)
        self.assertIn("Cached publisher preview", page)

    def test_rolling_native_dates_keep_storage_and_caches_bounded(self):
        start = datetime(2027, 1, 1, 12, tzinfo=UTC)
        payload = native.encode(document())
        for offset in range(20):
            day = (start + timedelta(days=offset)).date().isoformat()
            for kind in ("gm", "gn"):
                (self.root / "daily" / f"{day}.{kind}.json").write_text(payload)
        now = start
        app = BrowserApp(self.root, now=lambda: now)
        before = {p for p in self.root.rglob("*") if p.is_file()}
        with patch.dict(sys.modules, {"markdown": None}):
            for offset in range(20):
                now = start + timedelta(days=offset)
                for kind in ("gm", "gn"):
                    app.page(now.date().isoformat(), kind, False)
                self.assertLessEqual(len(app.cache.items), 14)
                self.assertLessEqual(app.cache.size, 16 * 1024 * 1024)
        self.assertEqual(before, {p for p in self.root.rglob("*") if p.is_file()})
        self.assertFalse((self.root / "browser").exists())

    def test_dispatch_requests_native_format_without_overriding_user_model(self):
        app = self.app()
        chamber = FakeChamber()
        app.chamber = chamber
        job = {"id": "a" * 32, "date": DATE, "kind": "gm", "state": "starting"}
        app.jobs[DATE + ".gm"] = job
        app.dispatch(job)
        prompt = next(
            args["prompt"] for action, args in chamber.calls if action == "session.send"
        )
        self.assertEqual(
            prompt,
            f"/gm\nBrowser job: {job['id']}\nRuntime: {app.runtime}\nWebsite language: en",
        )
        self.assertNotIn("briefing-json", prompt)
        self.assertLess(len(prompt), 250)
        self.assertNotIn("model", chamber.calls[0][1])


class NativeHTTPTests(HTTPFixture):
    def test_native_download_and_read_only_source_mime(self):
        payload = native.encode(document())
        (self.root / "daily" / f"{self.date}.gm.json").write_text(payload)
        with urlopen(self.address + "/gm") as response:
            self.assertNotIn('class="briefing-tools"', response.read().decode())
            self.assertEqual(response.headers["Cache-Control"], "no-store")
        with urlopen(self.address + f"/d/{self.date}/gm.json") as response:
            self.assertEqual(response.read(), payload.encode())
            self.assertIn("application/json", response.headers["Content-Type"])
            self.assertEqual(response.headers["Cache-Control"], "no-store")
        with self.assertRaises(HTTPError) as error:
            urlopen(self.address + f"/d/{self.date}/gm.md")
        self.assertEqual(error.exception.code, 404)
        error.exception.close()

    def test_old_html_addresses_redirect_permanently_with_their_query(self):
        from http.client import HTTPConnection
        from urllib.parse import urlsplit

        for old, clean in (
            ("/gm.html", "/gm"),
            ("/gn.html?section=news", "/gn?section=news"),
            (f"/d/{self.date}/gm.html", f"/d/{self.date}/gm"),
            ("/offline/gn.html", "/offline/gn"),
        ):
            connection = HTTPConnection(urlsplit(self.address).netloc)
            self.addCleanup(connection.close)
            connection.request("GET", old)
            response = connection.getresponse()
            response.read()
            self.assertEqual(
                (response.status, response.headers["Location"]), (308, clean)
            )

    def test_damaged_native_source_fails_without_modifying_it(self):
        source = self.root / "daily" / f"{self.date}.gm.json"
        source.write_text('{"v":999}')
        with self.assertRaises(HTTPError) as error:
            urlopen(self.address + "/gm")
        self.assertEqual(error.exception.code, 404)
        error.exception.close()
        self.assertEqual(source.read_text(), '{"v":999}')

    def test_event_date_validation_and_glance_overlap_escaping(self):
        from goodmorning.briefings import briefing_document as native
        from goodmorning.briefings import briefing_glance as glance

        bad = document("gm")
        bad["sections"].append(
            [
                "schedule",
                [
                    [
                        "events",
                        [
                            [
                                "a" * 16,
                                1,
                                '2034-03-17" onclick="alert(1)',
                                "09:00–10:00",
                                "Sync",
                                "",
                                "",
                            ]
                        ],
                    ]
                ],
            ]
        )
        with self.assertRaisesRegex(ValueError, "invalid event date"):
            native.validate(bad)

        row_html = glance.event_row(
            '2034-03-17" onclick="x',
            {
                "timed": True,
                "start": "09:00",
                "end": "10:00",
                "title": "Design",
                "place": "",
                "prep": "",
                "clash": {"title": "R&D <Review> ib_" + "a" * 16},
            },
        )
        self.assertIn('data-start="2034-03-17&quot; onclick=&quot;xT09:00"', row_html)
        self.assertIn("Overlaps R&amp;D &lt;Review&gt;", row_html)
        self.assertNotIn("&amp;amp;", row_html)
        self.assertNotIn("ib_" + "a" * 16, row_html)


def serve_fixture(directory):
    from goodmorning.web.briefing_server import serve_live

    root = Path(directory)
    (root / "daily").mkdir(exist_ok=True)
    returning_viewer(root)
    (root / "profile.md").write_text("timezone: Europe/London\n")
    current = datetime(2034, 3, 17, 12, tzinfo=UTC)
    for offset in range(7):
        day = (current - timedelta(days=offset)).date().isoformat()
        for kind in ("gm", "gn"):
            doc = document(kind)
            if offset in (0, 1):
                target = (
                    day
                    if kind == "gm"
                    else (current - timedelta(days=offset) + timedelta(days=1))
                    .date()
                    .isoformat()
                )
                section = next(
                    section
                    for section in doc["sections"]
                    if section[0] == ("schedule" if kind == "gm" else "tomorrow")
                )
                if offset == 1:
                    section[1] = [
                        [
                            "p",
                            "No timed appointments; the untimed tasks still need attention.",
                        ]
                    ]
                    section[2] = "Leave room for the untimed work."
                section[1].append(
                    [
                        "flexible",
                        [
                            [
                                target,
                                "open",
                                "Synthetic reimbursement",
                                "No fixed time; keep the receipt.",
                            ],
                            [
                                target,
                                "partial",
                                "Synthetic experiment question",
                                "Preserve the reported constraints.",
                            ],
                        ],
                    ]
                )
            if offset == 1:
                doc["lang"] = "zh-CN"
                doc["greeting"] = "早上好。" if kind == "gm" else "晚上好。"
                for section in doc["sections"]:
                    section.append("今日安排")
            if offset == 2:
                doc["sections"].append(
                    [
                        "notes",
                        [
                            [
                                "table",
                                ["Outcome", "Next step"],
                                [
                                    [
                                        "Partial — not done",
                                        "Ask before changing the plan",
                                    ]
                                ],
                            ]
                        ],
                        "A separate assessment.",
                        "User-reported progress",
                    ]
                )
            if offset == 3:
                doc["sections"] = [
                    [
                        "notes",
                        [["p", "Weather/schedule unavailable; do not invent data."]],
                        "",
                        "Material gaps",
                    ]
                ]
            if offset == 4:
                doc["sections"].append(
                    [
                        "notes",
                        [
                            [
                                "p",
                                "<script>literal text</script> ## not navigation",
                                [
                                    [
                                        "Warning source",
                                        "https://example.org/warning?a=1&b=2",
                                    ]
                                ],
                            ]
                        ],
                        "",
                        "Literal text",
                    ]
                )
            if offset == 5:
                doc["sections"].append(
                    [
                        "still-open",
                        [
                            [
                                "tasks",
                                [
                                    [status, status + " outcome", "Actual report only."]
                                    for status in ("open", "done", "partial", "blocked")
                                ],
                            ]
                        ],
                    ]
                )
            if offset == 6:
                doc["sections"] = [
                    [
                        "notes",
                        [["p", ("Saved detail " * 30) + str(index)]],
                        "",
                        f"Custom {index}",
                    ]
                    for index in range(80)
                ]
            doc["sections"][-1][1].append(["p", f"CONTENT_END_{kind}_{day}"])
            (root / "daily" / f"{day}.{kind}.json").write_text(native.encode(doc))
    serve_live(BrowserApp(root, now=lambda: current), 0)


class ScheduleNoteSafetyTests(unittest.TestCase):
    def test_schedule_note_rejects_free_claim_and_zero_rain_drops_up_to(self):
        with self.assertRaises(ValueError):
            native.section_note(
                "Both evening meetings are marked canceled, so tonight looks unexpectedly free.",
                "en",
                "schedule",
            )
        with self.assertRaises(ValueError):
            native.section_note("今晚彻底空出来了。", "zh-CN", "schedule")
        with self.assertRaises(ValueError):
            native.section_note("No meetings tonight, so relax!", "en", "schedule")
        native.section_note(
            "The 19:00 pathology invite was replaced — same time, new Teams link.",
            "en",
            "schedule",
        )
        native.section_note(
            "Both pathology meetings are canceled — the first mentions a new Teams invite, so keep an eye out for it!",
            "en",
            "schedule",
        )
        frame = {
            "past": 0,
            "snow": False,
            "hours": [[12.0, 0.0, None] for _ in range(native.FRAME_HOURS)],
        }
        title, sub = native.weather_summary(
            "precipitation", frame, lambda s, **kw: s.format(**kw)
        )
        self.assertEqual(title, "Dry")
        self.assertEqual(sub, "0% chance of rain")


if __name__ == "__main__":
    if "--serve-fixture" in sys.argv:
        serve_fixture(sys.argv[-1])
    else:
        unittest.main()
