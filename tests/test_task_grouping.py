"""Project-grouped Tasks and humanized Reminders on synthetic runtimes only."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))

import unittest

from goodmorning.records import routing


class GroupingTests(unittest.TestCase):
    def test_detail_cleanup_keeps_genuine_notes_only(self):
        # Legacy saved rows repeat the title and structured fields; display drops them.
        for title, detail, expected in [
            ("Write paper", "Write paper", ""),
            ("Write paper", "Write paper | deadline 2026-12-31 (soft)", ""),
            ("Buy milk", "Attach signed figures.", "Attach signed figures."),
            ("T", "T · Project: Atlas · Due: 2026-10-16 · To be scheduled", ""),
            ("T", "T · Project: Atlas · Due: 2026-10-16 · No workday assigned", ""),
            ("T", "T · Project: Atlas · Due: 2026-10-16 · 还没定在哪天做", ""),
            ("T", "Bring ID · 项目：Atlas · 待安排", "Bring ID"),
        ]:
            self.assertEqual(routing.clean_task_detail(title, detail), expected, detail)

    def test_action_cells_have_no_title_echo_or_workday_suffix(self):
        row = {
            "id": "task_1",
            "revision": 1,
            "occurrence_id": "",
            "date": "",
            "status": "open",
            "title": "Calculate ranking",
            "detail": "Calculate ranking | deadline 2026-10-11",
            "project": "YuQuant",
            "optional": False,
            "priority": "",
            "due_date": "2026-10-11",
            "due_at": "",
            "timezone": "",
            "group": "deadline",
            "source_entry_id": "ib_1",
            "owner": "tasks",
            "report_detail": "",
            "created_at": "2026-10-11T12:00:00+01:00",
        }
        cells = routing.action_cells(row)
        detail = cells[-1]
        self.assertNotIn("Calculate ranking |", detail)
        self.assertNotIn("To be scheduled", detail)
        self.assertIn("Project: YuQuant", detail)
        self.assertIn("Due: 2026-10-11", detail)

    def test_actions_group_by_project_and_lift_shared_due(self):
        rows = [
            [
                "task_aaaaaaaaaaaaaaaa",
                1,
                "",
                "",
                "open",
                "Write paper",
                "Write paper | deadline 2026-12-31 (soft) · Project: MRHarmon · Soft target: 2026-12-31 · To be scheduled",
            ],
            [
                "task_dddddddddddddddd",
                1,
                "",
                "",
                "open",
                "Fix blur",
                "Fix blur | deadline 2026-12-31 (soft) · Project: MRHarmon · Soft target: 2026-12-31 · To be scheduled",
            ],
            [
                "task_aaaaaaaaaaaaaaaa2",
                1,
                "",
                "",
                "open",
                "Calculate ranking",
                "Calculate ranking | deadline 2026-10-11 · Project: YuQuant · Due: 2026-10-11 · To be scheduled",
            ],
        ]
        from goodmorning.web import ui_json

        block = ui_json._actions_block(["actions", rows], "2026-10-11", "tasks")
        self.assertEqual(len(block["days"]), 1)
        self.assertEqual(block["days"][0]["label"], "To be scheduled")
        by_project = {p["project"]: p for p in block["days"][0]["projects"]}
        self.assertEqual(set(by_project), {"MRHarmon", "YuQuant"})
        self.assertEqual(
            by_project["MRHarmon"]["shared_due"], "Soft target: Thu, Dec 31"
        )
        self.assertEqual(len(by_project["MRHarmon"]["items"]), 2)
        for item in by_project["MRHarmon"]["items"]:
            self.assertNotIn("Soft target: Thu, Dec 31", item["detail"])
            self.assertNotIn("Project: MRHarmon", item["detail"])
            self.assertNotIn("To be scheduled", item["detail"])

    def test_urgent_hard_due_group_sorts_first_and_stays_open(self):
        from goodmorning.web import ui_json

        rows = [
            [
                "task_m1",
                1,
                "",
                "",
                "open",
                "Write paper",
                "Extra · Project: MRHarmon · Soft target: 2026-12-31",
            ],
            [
                "task_m2",
                1,
                "",
                "",
                "open",
                "Fix blur",
                "Extra · Project: MRHarmon · Soft target: 2026-12-31",
            ],
            [
                "task_m3",
                1,
                "",
                "",
                "open",
                "Add tests",
                "Extra · Project: MRHarmon · Soft target: 2026-12-31",
            ],
            [
                "task_m4",
                1,
                "",
                "",
                "open",
                "Improve scans",
                "Extra · Project: MRHarmon · Soft target: 2026-12-31",
            ],
            [
                "task_y1",
                1,
                "",
                "",
                "open",
                "Calculate ranking",
                "Extra · Project: YuQuant · Due: 2026-10-11",
            ],
        ]
        block = ui_json._actions_block(["actions", rows], "2026-10-11", "tasks")
        projects = block["days"][0]["projects"]
        self.assertEqual(projects[0]["project"], "YuQuant")
        self.assertTrue(projects[0]["default_open"])

    def test_decisions_are_cards_with_human_times(self):
        from goodmorning.web import ui_json

        rows = [
            [
                "abcdefabcdefabcd",
                1,
                "Review calendar change: Canceled: Imperial-QMUL Catchup",
                "outlook · 2026-10-23T11:00:00+00:00 · 2026-10-23T12:00:00+00:00 · confirmed",
            ]
        ]
        block = ui_json._decisions_block(["decisions", rows], "2026-10-11")
        item = block["items"][0]
        self.assertEqual(item["kind"], "calendar_change")
        self.assertEqual(item["title"], "Canceled: Imperial-QMUL Catchup")
        self.assertNotIn("Review calendar change", item["title"])
        self.assertNotIn("2026-10-23T11", item["detail"])
        self.assertIn("Fri, Oct 23 11:00–12:00", item["detail"])
        # An applied calendar change is a notice; other reminders offer a way to talk them through.
        self.assertFalse(item["reviewable"])
        idea_block = ui_json._decisions_block(
            [
                "decisions",
                [["ib_abcdefabcdefabcd", 1, "Pick a venue", "Two options saved"]],
            ],
            "2026-10-11",
        )
        self.assertEqual(idea_block["items"][0]["title"], "Pick a venue")
        self.assertTrue(idea_block["items"][0]["reviewable"])
        self.assertEqual(idea_block["items"][0]["idea_entry_id"], "ib_abcdefabcdefabcd")

    def test_calendar_change_copy_says_what_changed_with_human_times(self):
        from goodmorning.web import language as ui

        token = ui.CURRENT.set("en")
        meeting = {
            "subject": "Planning sync",
            "start": "2026-10-23T10:00:00+00:00",
            "end": "2026-10-23T11:00:00+00:00",
            "all_day": False,
            "status": "confirmed",
            "location": "Room 1",
            "notes": "Agenda",
        }
        copy = lambda before, after: routing.calendar_change_copy(
            {"before": before, "after": after}, "Europe/London", ui
        )
        try:
            self.assertEqual(
                copy(None, meeting),
                ("New: Planning sync", ["Fri, Oct 23 11:00–12:00", "Room 1"]),
            )
            self.assertEqual(
                copy(meeting, {**meeting, "status": "cancelled"}),
                ("Canceled: Planning sync", ["Fri, Oct 23 11:00–12:00"]),
            )
            self.assertIsNone(copy(meeting, {**meeting, "notes": "New agenda"}))
            self.assertIsNone(copy(None, {**meeting, "status": "cancelled"}))
            moved = {
                **meeting,
                "start": "2026-10-23T13:00:00+00:00",
                "end": "2026-10-23T14:00:00+00:00",
                "location": "Room 2",
            }
            self.assertEqual(
                copy(meeting, moved),
                (
                    "Changed: Planning sync",
                    ["Fri, Oct 23 11:00–12:00 → 14:00–15:00", "Place: Room 1 → Room 2"],
                ),
            )
            renamed = {
                **meeting,
                "subject": "Roadmap",
                "start": "2026-10-26T10:00:00+00:00",
                "end": "2026-10-26T11:00:00+00:00",
            }
            renamed.pop("location")
            self.assertEqual(
                copy(meeting, renamed),
                (
                    "Changed: Roadmap",
                    [
                        "Renamed from “Planning sync”",
                        "Fri, Oct 23 11:00–12:00 → Mon, Oct 26 10:00–11:00",
                        "No place listed now (was Room 1)",
                    ],
                ),
            )
        finally:
            ui.CURRENT.reset(token)


if __name__ == "__main__":
    unittest.main()
