"""Focused calendar pipeline tests; all data is synthetic."""

import contextlib
import io
import json
import os
import sqlite3
import sys
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from datetime import UTC, datetime
from pathlib import Path
from unittest.mock import patch
from zoneinfo import ZoneInfo

from support import TEMP_ROOT

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.calendar.calendar_store import (
    CalendarStore,
    endpoints,
    normalize,
    read_stats,
)
from goodmorning.calendar.secretary_calendar import custom_event, main
from goodmorning.records.state import blank_state, rebuild_index


def event(**changes):
    return {
        "subject": "Group meeting",
        "start": "2026-10-10T09:00:00+01:00",
        "end": "2026-10-10T10:00:00+01:00",
        "location": "Room 301",
        **changes,
    }


START = datetime(2026, 10, 10, tzinfo=UTC)
END = datetime(2026, 10, 11, tzinfo=UTC)


class StoreTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.path = str(Path(self.tmp.name) / "calendar.sqlite")
        self.env = patch.dict(os.environ, {"CALENDAR_DB_PATH": self.path})
        self.env.start()
        self.store = CalendarStore(self.path)

    def tearDown(self):
        self.store.close()
        self.env.stop()
        self.tmp.cleanup()

    def imported(self, **changes):
        self.store.import_events(
            "work", [{"external_id": "meeting-1", **event(**changes)}]
        )
        return self.store.con.execute(
            "SELECT id FROM events WHERE external_id='meeting-1'"
        ).fetchone()[0]

    def test_custom_dedup_and_positional_notes(self):
        parsed = custom_event("2026-10-10 09:00-10:00 | Meeting | | Bring card", UTC)
        self.assertNotIn("location", parsed)
        self.assertEqual(parsed["notes"], "Bring card")
        first = self.store.add(parsed)
        self.assertEqual(first, self.store.add(parsed))
        self.assertEqual(len(self.store.history(first)), 1)

    def test_credentials_are_redacted_before_any_import_history_is_saved(self):
        secret = "fictional-meeting-secret"
        data = event(
            notes="Bring slides.\nPasscode: "
            + secret
            + "\nhttps://teams.microsoft.com/meet/123?p="
            + secret
        )
        self.store.import_events("work", [{"external_id": "meeting", **data}])
        dump = "\n".join(self.store.con.iterdump())
        self.assertFalse(
            secret in dump, "meeting credentials reached the calendar database"
        )
        raw = self.store.query(START, END, details=True)[0]
        self.assertIn("Bring slides", raw["notes"])

    def test_redaction_is_idempotent_and_keeps_adjacent_preparation_and_public_links(
        self,
    ):
        from goodmorning.calendar.calendar_safety import safe_text

        text = 'Join with Passcode: "fictional secret". Bring slides. https://example.org/registration?p=2'
        redacted = safe_text(text)
        self.assertFalse("fictional secret" in redacted)
        self.assertIn("Bring slides", redacted)
        self.assertIn("https://example.org/registration?p=2", redacted)
        self.assertEqual(safe_text(redacted), redacted)

    def test_redaction_handles_uppercase_schemes_and_trailing_punctuation(self):
        from goodmorning.calendar.calendar_safety import clean_preparation, safe_text

        self.assertEqual(
            safe_text("Join HTTPS://MEET.GOOGLE.COM/ABC-DEFG-HIJ."),
            "Join [protected link omitted; use original invitation].",
        )
        self.assertEqual(
            safe_text("Join 'HTTPS://MEET.GOOGLE.COM/ABC-DEFG-HIJ'"),
            "Join '[protected link omitted; use original invitation]'",
        )
        self.assertEqual(
            safe_text("Join “HTTPS://MEET.GOOGLE.COM/ABC-DEFG-HIJ”"),
            "Join “[protected link omitted; use original invitation]”",
        )
        self.assertEqual(
            safe_text("Join 「https://meet.google.com/abc-defg-hij」"),
            "Join 「[protected link omitted; use original invitation]」",
        )
        self.assertEqual(
            safe_text("Link (https://zoom.us/j/123456789)!"),
            "Link ([protected link omitted; use original invitation])!",
        )
        self.assertEqual(
            safe_text("Doc HTTPS://example.org/x?token=secret,"),
            "Doc [protected link omitted; use original invitation],",
        )
        pw_link = "Password: https://zoom.us/j/123?pwd=x"
        redacted_pw_link = safe_text(pw_link)
        self.assertEqual(
            redacted_pw_link, "Password: [omitted; use original invitation]"
        )
        self.assertEqual(safe_text(redacted_pw_link), redacted_pw_link)
        self.assertEqual(clean_preparation(pw_link), "")
        self.assertEqual(clean_preparation(clean_preparation(pw_link)), "")
        self.assertEqual(
            clean_preparation("Bring slides.\nHTTPS://aka.ms/JoinTeamsMeeting."),
            "Bring slides.",
        )

    def test_teams_boilerplate_is_not_briefing_preparation(self):
        from goodmorning.calendar.calendar_safety import clean_preparation

        boilerplate = (
            "______________________________________________________________________\n"
            "Microsoft Teams meeting Join: [protected link omitted; use original invitation] "
            "Meeting ID: 385 888 978 982 162 Passcode: [omitted; use original invitation]\n"
            "______________________________________________________________________\n"
            "Need help?https://aka.ms/JoinTeamsMeeting?omkt=en-GB> | "
            "System reference:<[protected link omitted; use original invitation]> "
            "For organisers: Meeting options<https://teams.microsoft.com/meetingOptions/?organizerId=abc>\n"
            "[Company Logo] Privacy and security<https://www.imperial.ac.uk/media/x.pdf>\n"
            "______________________________________________________________________"
        )
        self.assertEqual(clean_preparation(boilerplate), "")
        self.assertEqual(clean_preparation(clean_preparation(boilerplate)), "")
        mixed = (
            "Bring slides.\nMicrosoft Teams meeting Join: "
            "https://teams.microsoft.com/l/meetup-join/abc\nMeeting ID: 123"
        )
        self.assertEqual(clean_preparation(mixed), "Bring slides.")
        public = "Bring slides. https://example.org/registration?p=2"
        self.assertEqual(clean_preparation(public), public)
        cjk = "请带好实验数据报告\nMicrosoft Teams meeting Join: https://teams.microsoft.com/l/meetup-join/abc"
        self.assertEqual(clean_preparation(cjk), "请带好实验数据报告")
        self.assertEqual(clean_preparation("———\n。。。"), "")

    def test_teams_pstn_dial_in_boilerplate_is_stripped(self):
        from goodmorning.calendar.calendar_safety import clean_preparation

        dial_in = (
            "Microsoft Teams Meeting · Dial in by phone\n"
            "+44 20 7660 8164,,977110900# tel:+442076608164,,977110900# United Kingdom, City of London\n"
            "Find a local number https://dialin.teams.cloud.microsoft/f9f35326-5b0f-4124-8774-bbda5b88462e?id=977110900\n"
            "Phone conference ID: 977 110 900#\n"
            "Reset dial-in PIN https://dialin.teams.cloud.microsoft/usp/pstnconferencing"
        )
        self.assertEqual(clean_preparation(dial_in), "")
        self.assertEqual(clean_preparation(clean_preparation(dial_in)), "")
        mixed = "Bring slides.\n" + dial_in
        self.assertEqual(clean_preparation(mixed), "Bring slides.")
        normal_phone = "Call reception at 555-0199 on arrival."
        self.assertEqual(clean_preparation(normal_phone), normal_phone)

    def test_schedule_query_filters_boilerplate_but_show_keeps_original(self):
        notes = (
            "Bring slides.\nMicrosoft Teams meeting Join: "
            "https://teams.microsoft.com/l/meetup-join/abc\nMeeting ID: 123"
        )
        eid = self.imported(notes=notes)
        rows = self.store.query(START, END, details=True)
        self.assertEqual(rows[0]["notes"], "Bring slides.")
        shown = self.store.get(eid)
        self.assertIn("Microsoft Teams meeting Join", shown["approved"]["notes"])
        # Pure boilerplate yields no preparation notes in schedule reads.
        self.store.change(
            eid,
            "update",
            shown["revision"],
            {
                "notes": "Microsoft Teams meeting Join: https://teams.microsoft.com/l/meetup-join/abc"
            },
        )
        rows = self.store.query(START, END, details=True)
        self.assertNotIn("notes", rows[0])

    def test_legacy_record_output_is_redacted_without_rewriting_database(self):
        secret = "fictional-legacy-secret"
        eid = self.store.add(event())
        legacy = event(notes="Passcode: " + secret)
        self.store.con.execute(
            "UPDATE events SET approved_json=? WHERE id=?", (json.dumps(legacy), eid)
        )
        self.store.con.commit()
        from goodmorning.calendar.calendar_store import encode

        self.assertFalse(secret in encode(self.store.get(eid)))
        self.assertTrue(
            secret
            in self.store.con.execute(
                "SELECT approved_json FROM events WHERE id=?", (eid,)
            ).fetchone()[0]
        )

    def test_imports_apply_directly_and_source_changes_keep_notice_and_wording(self):
        from goodmorning.records.display import wording

        eid = self.imported(notes="Lengthy provider description")
        self.assertEqual(self.store.query(START, END)[0]["subject"], "Group meeting")
        words = {
            lang: {"morning": {"title": title, "detail": ""}, "schedule": title}
            for lang, title in (("en", "Team sync"), ("zh", "团队例会"))
        }
        current = self.store.change(
            eid, "update", 1, {"notice": {"morning": 2}, "display": words}
        )
        self.assertEqual(
            self.store.import_events(
                "work",
                [
                    {
                        "external_id": "meeting-1",
                        **event(notes="Lengthy provider description"),
                    }
                ],
            )["unchanged"],
            1,
        )
        self.store.import_events(
            "work",
            [
                {
                    "external_id": "meeting-1",
                    **event(
                        start="2026-10-10T11:00:00+01:00",
                        end="2026-10-10T12:00:00+01:00",
                        notes="Lengthy provider description",
                    ),
                }
            ],
        )
        moved = self.store.get(eid)["approved"]
        self.assertEqual(
            (moved["start"], moved["notice"]),
            ("2026-10-10T10:00:00+00:00", {"morning": 2}),
        )
        self.assertEqual(
            wording(moved, "event", "morning", "en")["title"], "Team sync"
        )  # Only the time moved.
        self.store.import_events(
            "work",
            [{"external_id": "meeting-1", **event(subject="Renamed by organizer")}],
        )
        renamed = self.store.get(eid)
        self.assertIsNone(wording(renamed["approved"], "event", "morning", "en"))
        self.assertEqual(renamed["revision"], current["revision"] + 2)
        self.assertEqual(len(self.store.history(eid)), 4)

    def test_source_cancellation_applies(self):
        eid = self.imported()
        self.store.import_events(
            "work", [{"external_id": "meeting-1", "status": "cancelled"}]
        )
        self.assertEqual(self.store.query(START, END), [])
        self.assertEqual(self.store.get(eid)["approved"]["status"], "cancelled")

    def test_pending_reviews_from_older_versions_apply_once(self):
        eid = self.imported()
        self.store.con.execute(
            "UPDATE events SET review='pending',approved_json=NULL,starts=NULL,ends=NULL WHERE id=?",
            (eid,),
        )
        self.store.con.commit()
        self.assertEqual(self.store.query(START, END), [])
        self.assertEqual(self.store.apply_pending("calendar-feed"), 1)
        self.assertEqual(self.store.query(START, END)[0]["subject"], "Group meeting")
        self.assertEqual(self.store.apply_pending("calendar-feed"), 0)

    def test_changes_cover_imports_after_the_previous_edition_sync(self):
        stamp = lambda: datetime.now(UTC).isoformat()
        moved = self.imported()
        self.store.import_events(
            "work", [{"external_id": "gone", **event(subject="Lunch")}]
        )
        self.store.mark("2026-10-09.gn", stamp())
        started = stamp()  # This edition's own sync follows its start.
        self.store.import_events(
            "work",
            [
                {
                    "external_id": "meeting-1",
                    **event(
                        start="2026-10-10T11:00:00+01:00",
                        end="2026-10-10T12:00:00+01:00",
                    ),
                },
                {"external_id": "gone", "status": "cancelled"},
                {"external_id": "new", **event(subject="Review")},
            ],
        )
        self.store.change(
            moved, "update", self.store.get(moved)["revision"], {"location": "Room 9"}
        )  # Secretary edits are not reported.
        self.store.mark("2026-10-10.gm", started)
        changes = {
            c["after"]["subject"]: c for c in self.store.changes("2026-10-10.gm")
        }
        self.assertEqual(set(changes), {"Group meeting", "Lunch", "Review"})
        self.assertEqual(
            changes["Group meeting"]["before"]["start"], "2026-10-10T08:00:00+00:00"
        )
        self.assertEqual(changes["Group meeting"]["after"]["location"], "Room 9")
        self.assertIsNone(changes["Review"]["before"])
        self.assertEqual(changes["Lunch"]["after"]["status"], "cancelled")
        self.assertEqual(
            len(self.store.changes("2026-10-09.gn")), 3
        )  # The first edition reports from its own start; its window stays open.
        self.store.mark("2026-10-10.gn", stamp())
        self.assertEqual(
            self.store.changes("2026-10-10.gn"), []
        )  # The morning's sync is not reported twice.
        self.assertEqual(
            self.store.changes("2026-10-11.gm"), []
        )  # Unmarked editions report nothing.

    def test_update_cancel_and_history(self):
        eid = self.store.add(event())
        revised = self.store.change(
            eid, "update", 1, {"subject": "New title"}, "test-session"
        )
        self.assertEqual(revised["revision"], 2)
        self.store.change(eid, "cancel", 2)
        self.assertEqual(self.store.query(START, END), [])
        self.assertEqual(self.store.history(eid)[1]["actor"], "test-session")
        self.assertEqual(
            self.store.history(eid)[-1]["snapshot"]["approved"]["subject"],
            "Group meeting",
        )
        with self.assertRaisesRegex(ValueError, "edited or cancelled"):
            self.store.add(event())

    def test_import_batches_are_atomic(self):
        with self.assertRaises(ValueError):
            self.store.import_events(
                "work",
                [
                    {"external_id": "valid", **event()},
                    {"external_id": "bad", **event(end="bad")},
                ],
            )
        self.assertEqual(self.store.stats()["total"], 0)
        with self.assertRaises(ValueError):
            self.store.import_events(
                "work",
                [
                    {"external_id": "same", **event()},
                    {"external_id": "same", **event()},
                ],
            )
        self.assertEqual(self.store.stats()["total"], 0)

    def test_identity_not_title_dedup(self):
        self.store.import_events(
            "work",
            [
                {"external_id": "same", "occurrence_id": "1", **event()},
                {"external_id": "same", "occurrence_id": "2", **event()},
            ],
        )
        self.store.import_events("personal", [{"external_id": "same", **event()}])
        self.assertEqual(len(self.store.query(START, END)), 3)
        self.assertEqual(len(self.store.query(START, END, source="work")), 2)
        self.assertEqual(self.store.import_events("work", [])["changed"], 0)
        self.assertEqual(len(self.store.query(START, END)), 3)

    def test_overlap_and_exclusive_midnight(self):
        self.store.add(event(start="2026-10-09T23:00:00Z", end="2026-10-10T00:00:00Z"))
        self.store.add(event(start="2026-10-09T23:00:00Z", end="2026-10-10T01:00:00Z"))
        self.store.add(event(start="2026-10-11T00:00:00Z", end="2026-10-11T01:00:00Z"))
        self.assertEqual(len(self.store.query(START, END)), 1)

    def test_all_day_dst_and_overnight(self):
        eid = self.store.add(
            event(
                all_day=True,
                timezone="Europe/London",
                start="2026-10-25",
                end="2026-10-26",
            )
        )
        row = self.store.get(eid)
        self.assertEqual(row["ends"] - row["starts"], 25 * 3600)
        self.store.add(event(start="2026-10-10T23:30:00Z", end="2026-10-11T01:00:00Z"))
        self.assertEqual(len(self.store.query(START, END)), 1)

    def test_invalid_dates_and_unknown_fields(self):
        for data in (
            event(start="2026-10-10T09:00:00"),
            event(end="2026-10-10T07:00:00Z"),
            event(subject=""),
            event(recurrence="FREQ=DAILY"),
            event(all_day="yes"),
            {"subject": "Missing times"},
        ):
            with self.subTest(data=data), self.assertRaises(ValueError):
                normalize(data)

    def test_ambiguous_shorthand_requires_offsets(self):
        tz = ZoneInfo("Europe/London")
        for text in (
            "2026-10-25 01:30-02:30 | Meeting",
            "2026-03-29 01:30-02:30 | Meeting",
        ):
            with self.assertRaisesRegex(ValueError, "local time"):
                custom_event(text, tz)

    def test_compact_output_pagination_and_details(self):
        for i in range(3):
            self.store.add(event(subject=f"Meeting {i}", notes="x" * 5000))
        rows = self.store.query(START, END, limit=2)
        self.assertEqual(len(rows), 2)
        self.assertNotIn("notes", rows[0])
        self.assertEqual(len(self.store.query(START, END, offset=2)), 1)
        self.assertEqual(
            len(self.store.query(START, END, details=True)[0]["notes"]), 5000
        )

    def test_stale_writes_across_connections(self):
        eid = self.store.add(event())
        other = CalendarStore(self.path)
        try:
            self.store.change(eid, "update", 1, {"location": "New room"})
            with self.assertRaisesRegex(ValueError, "changed"):
                other.change(eid, "cancel", 1)
        finally:
            other.close()

    def test_concurrent_adds_are_idempotent(self):
        def add_once(_):
            store = CalendarStore(self.path)
            try:
                return store.add(event())
            finally:
                store.close()

        with ThreadPoolExecutor(max_workers=4) as pool:
            ids = list(pool.map(add_once, range(8)))
        self.assertEqual(len(set(ids)), 1)
        self.assertEqual(self.store.stats()["total"], 1)
        self.assertEqual(len(self.store.history(ids[0])), 1)

    def test_failed_history_write_rolls_back_event(self):
        self.store.con.execute(
            "CREATE TRIGGER fail_history BEFORE INSERT ON history "
            "BEGIN SELECT RAISE(ABORT, 'test failure'); END"
        )
        with self.assertRaises(sqlite3.IntegrityError):
            self.store.add(event())
        self.assertEqual(self.store.stats()["total"], 0)

    def test_future_schema_is_not_rewritten(self):
        other_path = Path(self.tmp.name) / "future.sqlite"
        con = sqlite3.connect(other_path)
        con.execute("PRAGMA user_version=2")
        con.close()
        with self.assertRaisesRegex(ValueError, "version 2"):
            CalendarStore(str(other_path))
        con = sqlite3.connect(other_path)
        self.assertEqual(con.execute("PRAGMA user_version").fetchone()[0], 2)
        self.assertEqual(con.execute("PRAGMA journal_mode").fetchone()[0], "delete")
        con.close()

    def test_unrelated_database_is_not_modified(self):
        path = Path(self.tmp.name) / "unrelated.sqlite"
        con = sqlite3.connect(path)
        con.execute("CREATE TABLE unrelated(value TEXT)")
        con.close()
        with self.assertRaisesRegex(ValueError, "not a secretary calendar"):
            CalendarStore(str(path))
        con = sqlite3.connect(path)
        self.assertEqual(con.execute("PRAGMA user_version").fetchone()[0], 0)
        self.assertEqual(
            con.execute("SELECT name FROM sqlite_master WHERE type='table'").fetchall(),
            [("unrelated",)],
        )
        con.close()

    def test_readonly_never_creates_or_rewrites_storage(self):
        path = Path(self.tmp.name) / "missing" / "calendar.sqlite"
        with self.assertRaises(sqlite3.OperationalError):
            CalendarStore(str(path), readonly=True)
        self.assertFalse(path.parent.exists())
        store = CalendarStore(self.path, readonly=True)
        self.addCleanup(store.close)
        self.assertEqual(store.stats()["total"], 0)
        with self.assertRaises(sqlite3.OperationalError):
            store.con.execute("DELETE FROM events")

    def test_state_summary_reads_database_not_markdown(self):
        self.store.add(event())
        self.imported()
        summary = rebuild_index(self.tmp.name, blank_state())
        self.assertEqual(summary["calendar"]["custom"], 1)
        self.assertEqual(summary["calendar"]["imported"], 1)
        self.assertEqual(
            read_stats(str(Path(self.tmp.name) / "absent.sqlite"))["total"], 0
        )
        self.assertFalse((Path(self.tmp.name) / "absent.sqlite").exists())

    def test_all_day_endpoints_and_query_across_timezones(self):
        shanghai = ZoneInfo("Asia/Shanghai")
        london = ZoneInfo("Europe/London")
        new_york = ZoneInfo("America/New_York")

        london_dec14 = {
            "subject": "London Dec 14",
            "all_day": True,
            "timezone": "Europe/London",
            "start": "2026-12-14",
            "end": "2026-12-15",
        }
        shanghai_dec15 = {
            "subject": "Shanghai Dec 15",
            "all_day": True,
            "timezone": "Asia/Shanghai",
            "start": "2026-12-15",
            "end": "2026-12-16",
        }
        multiday = {
            "subject": "Conference",
            "all_day": True,
            "timezone": "Europe/London",
            "start": "2026-12-14",
            "end": "2026-12-16",
        }
        cancelled = {
            "subject": "Cancelled All Day",
            "all_day": True,
            "timezone": "Europe/London",
            "start": "2026-12-15",
            "end": "2026-12-16",
        }
        # endpoints() without tz keeps saved timezone; with tz (ZoneInfo or str) uses viewing tz.
        self.assertEqual(
            endpoints(london_dec14),
            (
                datetime(2026, 12, 14, 0, 0, tzinfo=london),
                datetime(2026, 12, 15, 0, 0, tzinfo=london),
            ),
        )
        self.assertEqual(
            endpoints(london_dec14, shanghai),
            (
                datetime(2026, 12, 14, 0, 0, tzinfo=shanghai),
                datetime(2026, 12, 15, 0, 0, tzinfo=shanghai),
            ),
        )
        self.assertEqual(
            endpoints(shanghai_dec15, "America/New_York"),
            (
                datetime(2026, 12, 15, 0, 0, tzinfo=new_york),
                datetime(2026, 12, 16, 0, 0, tzinfo=new_york),
            ),
        )

        self.store.add(london_dec14)
        self.store.add(shanghai_dec15)
        self.store.add(multiday)
        cancelled_id = self.store.add(cancelled)
        self.store.change(cancelled_id, "cancel", 1)

        # Eastward: London Dec 14 does not bleed into Shanghai Dec 15; multi-day Dec 14-15 appears on both days, not Dec 16.
        self.assertEqual(
            {
                e["subject"]
                for e in self.store.query(
                    datetime(2026, 12, 14, tzinfo=shanghai),
                    datetime(2026, 12, 15, tzinfo=shanghai),
                )
            },
            {"London Dec 14", "Conference"},
        )
        self.assertEqual(
            {
                e["subject"]
                for e in self.store.query(
                    datetime(2026, 12, 15, tzinfo=shanghai),
                    datetime(2026, 12, 16, tzinfo=shanghai),
                )
            },
            {"Shanghai Dec 15", "Conference"},
        )
        self.assertEqual(
            self.store.query(
                datetime(2026, 12, 16, tzinfo=shanghai),
                datetime(2026, 12, 17, tzinfo=shanghai),
            ),
            [],
        )

        # Westward: Shanghai Dec 15 does not bleed backward into Dec 14 in London or New York.
        for zone in (london, new_york):
            self.assertEqual(
                {
                    e["subject"]
                    for e in self.store.query(
                        datetime(2026, 12, 14, tzinfo=zone),
                        datetime(2026, 12, 15, tzinfo=zone),
                    )
                },
                {"London Dec 14", "Conference"},
            )
            self.assertEqual(
                {
                    e["subject"]
                    for e in self.store.query(
                        datetime(2026, 12, 15, tzinfo=zone),
                        datetime(2026, 12, 16, tzinfo=zone),
                    )
                },
                {"Shanghai Dec 15", "Conference"},
            )
            self.assertEqual(
                self.store.query(
                    datetime(2026, 12, 13, tzinfo=zone),
                    datetime(2026, 12, 14, tzinfo=zone),
                ),
                [],
            )

        # Sub-day windows and exclusive midnight end boundary.
        self.assertEqual(
            {
                e["subject"]
                for e in self.store.query(
                    datetime(2026, 12, 15, 9, 0, tzinfo=shanghai),
                    datetime(2026, 12, 15, 17, 0, tzinfo=shanghai),
                )
            },
            {"Shanghai Dec 15", "Conference"},
        )
        self.assertEqual(
            {
                e["subject"]
                for e in self.store.query(
                    datetime(2026, 12, 14, 22, 0, tzinfo=shanghai),
                    datetime(2026, 12, 15, 0, 0, tzinfo=shanghai),
                )
            },
            {"London Dec 14", "Conference"},
        )
        self.assertEqual(
            {
                e["subject"]
                for e in self.store.query(
                    datetime(2026, 12, 14, 22, 0, tzinfo=shanghai),
                    datetime(2026, 12, 15, 2, 0, tzinfo=shanghai),
                )
            },
            {"London Dec 14", "Shanghai Dec 15", "Conference"},
        )

    def test_all_day_pagination_ordering_and_annual_projection_across_timezones(self):
        shanghai = ZoneInfo("Asia/Shanghai")
        london = ZoneInfo("Europe/London")

        # London all-day Dec 15 has stored starts=08:00+08, which is AFTER a 07:00+08 timed event in raw SQL `starts`.
        # Viewed in Shanghai, the all-day event starts at 00:00+08 and must sort before the 07:00+08 timed event.
        self.store.add(
            {
                "subject": "London All Day",
                "all_day": True,
                "timezone": "Europe/London",
                "start": "2026-12-15",
                "end": "2026-12-16",
            }
        )
        self.store.add(
            {
                "subject": "Early Flight",
                "start": "2026-12-15T07:00:00+08:00",
                "end": "2026-12-15T08:30:00+08:00",
            }
        )
        day_start = datetime(2026, 12, 15, tzinfo=shanghai)
        day_end = datetime(2026, 12, 16, tzinfo=shanghai)
        page1 = self.store.query(day_start, day_end, limit=1, offset=0)
        page2 = self.store.query(day_start, day_end, limit=1, offset=1)
        self.assertEqual([r["subject"] for r in page1], ["London All Day"])
        self.assertEqual([r["subject"] for r in page2], ["Early Flight"])

        # Annual repeating all-day events projected across timezones (including year boundary Jan 1).
        self.store.add(
            {
                "subject": "London Anniversary",
                "all_day": True,
                "timezone": "Europe/London",
                "start": "2025-01-01",
                "end": "2025-01-02",
                "repeat": {"yearly": True, "start": "2025-01-01"},
            }
        )
        self.store.add(
            {
                "subject": "Shanghai New Year",
                "all_day": True,
                "timezone": "Asia/Shanghai",
                "start": "2025-01-01",
                "end": "2025-01-02",
                "repeat": {"yearly": True, "start": "2025-01-01"},
            }
        )
        # Eastward in Shanghai: Jan 1 projected hits Jan 1 only, not Jan 2.
        self.assertEqual(
            {
                e["subject"]
                for e in self.store.query(
                    datetime(2026, 1, 1, tzinfo=shanghai),
                    datetime(2026, 1, 2, tzinfo=shanghai),
                )
            },
            {"London Anniversary", "Shanghai New Year"},
        )
        self.assertEqual(
            self.store.query(
                datetime(2026, 1, 2, tzinfo=shanghai),
                datetime(2026, 1, 3, tzinfo=shanghai),
            ),
            [],
        )
        # Westward in London: Jan 1 projected hits Jan 1 only, not Dec 31.
        self.assertEqual(
            self.store.query(
                datetime(2025, 12, 31, tzinfo=london),
                datetime(2026, 1, 1, tzinfo=london),
            ),
            [],
        )
        self.assertEqual(
            {
                e["subject"]
                for e in self.store.query(
                    datetime(2026, 1, 1, tzinfo=london),
                    datetime(2026, 1, 2, tzinfo=london),
                )
            },
            {"London Anniversary", "Shanghai New Year"},
        )

    def test_all_day_consumers_across_timezones(self):
        from goodmorning.records import letters, routing
        from goodmorning.records.inbox_store import InboxStore, initialize
        from goodmorning.records.task_store import TaskStore
        from goodmorning.web.briefing_server import BrowserApp
        from goodmorning.web.schedule import compact, day_event, event_card, saved_week

        root = Path(self.tmp.name)
        initialize(root)
        london_id = self.store.add(
            {
                "subject": "London Dec 14",
                "all_day": True,
                "timezone": "Europe/London",
                "start": "2026-12-14",
                "end": "2026-12-15",
            }
        )
        shanghai_id = self.store.add(
            {
                "subject": "Shanghai Dec 15",
                "all_day": True,
                "timezone": "Asia/Shanghai",
                "start": "2026-12-15",
                "end": "2026-12-16",
            }
        )
        self.store.add(
            {
                "subject": "Two-day retreat",
                "all_day": True,
                "timezone": "Asia/Shanghai",
                "start": "2026-12-15",
                "end": "2026-12-17",
            }
        )

        # Add a linked task planned for Dec 15 linked to london_id (Dec 14) and one for shanghai_id (Dec 15),
        # plus a prep task triggered by event_subject.
        inbox = InboxStore(root, write=True)
        try:
            inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Prep Dec 14",
                    "task": {
                        "title": "Prep Dec 14",
                        "planned_date": "2026-12-15",
                        "calendar_event_id": london_id,
                        "timezone": "Asia/Shanghai",
                    },
                },
                "ses-1",
                "k-link-14",
                "2026-12-10T09:00:00+08:00",
            )
            inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Prep Dec 15",
                    "task": {
                        "title": "Prep Dec 15",
                        "planned_date": "2026-12-15",
                        "calendar_event_id": shanghai_id,
                        "timezone": "Europe/London",
                    },
                },
                "ses-1",
                "k-link-15",
                "2026-12-10T09:00:00+00:00",
            )
            prep_receipt = inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Pack for Shanghai Dec 15",
                    "task": {
                        "title": "Pack for Shanghai Dec 15",
                        "timezone": "America/New_York",
                        "repeat": {
                            "event_subject": "Shanghai Dec 15",
                            "offset_days": -1,
                            "start": "2026-12-01",
                            "until": "2026-12-31",
                        },
                    },
                },
                "ses-1",
                "k-prep-ny",
                "2026-12-10T09:00:00-05:00",
            )
            task_store = TaskStore(inbox)
            prep_task = task_store.show(prep_receipt["task_id"])
            # TaskStore.event_days resolves the Shanghai all-day event to 2026-12-15 even in America/New_York.
            self.assertEqual(task_store.event_days(prep_task), {"2026-12-15"})

            # 1) Eastward view: profile in Asia/Shanghai
            (root / "profile.md").write_text(
                "timezone: Asia/Shanghai\nsecretary_language: English\n"
            )
            dec15_sh = routing.schedule(
                root, "2026-12-15", "gm", task_store, limit=None
            )
            self.assertEqual(
                {e["subject"] for e in dec15_sh["items"]},
                {"Shanghai Dec 15", "Two-day retreat"},
            )
            dec14_sh = routing.schedule(
                root, "2026-12-14", "gm", task_store, limit=None
            )
            self.assertEqual(
                [e["subject"] for e in dec14_sh["items"]], ["London Dec 14"]
            )
            # Linked task planned for Dec 15 must NOT attach to Dec 14's London event when viewed in Shanghai.
            self.assertEqual(dec14_sh["items"][0].get("linked_actions", []), [])
            self.assertEqual(
                routing.event_day(dec14_sh["items"][0], "Asia/Shanghai"), "2026-12-14"
            )
            self.assertEqual(
                routing.event_cells(dec14_sh["items"][0], "Asia/Shanghai")[0],
                "2026-12-14",
            )

            week_sh = saved_week(
                root, "Asia/Shanghai", datetime(2026, 12, 15, 4, 0, tzinfo=UTC), 0
            )
            by_day_sh = {
                d["date"]: [e["subject"] for e in d["events"]] for d in week_sh["days"]
            }
            self.assertEqual(by_day_sh["2026-12-14"], ["London Dec 14"])
            self.assertEqual(
                set(by_day_sh["2026-12-15"]), {"Shanghai Dec 15", "Two-day retreat"}
            )
            self.assertEqual(by_day_sh["2026-12-16"], ["Two-day retreat"])

            next_sh = letters.next_week(root, "Asia/Shanghai", "2026-12-13", "en")
            self.assertEqual(
                {(d, s) for d, t, s in next_sh["events"] if t == ""},
                {
                    ("2026-12-14", "London Dec 14"),
                    ("2026-12-15", "Shanghai Dec 15"),
                    ("2026-12-15", "Two-day retreat"),
                },
            )

            # 2) Westward view: profile in Europe/London and America/New_York
            for zone in ("Europe/London", "America/New_York"):
                (root / "profile.md").write_text(
                    f"timezone: {zone}\nsecretary_language: English\n"
                )
                dec14_w = routing.schedule(
                    root, "2026-12-14", "gm", task_store, limit=None
                )
                self.assertEqual(
                    [e["subject"] for e in dec14_w["items"]], ["London Dec 14"]
                )
                dec15_w = routing.schedule(
                    root, "2026-12-15", "gm", task_store, limit=None
                )
                by_subj = {e["subject"]: e for e in dec15_w["items"]}
                self.assertEqual(set(by_subj), {"Shanghai Dec 15", "Two-day retreat"})
                self.assertEqual(
                    routing.event_day(by_subj["Shanghai Dec 15"], zone), "2026-12-15"
                )
                self.assertEqual(
                    routing.event_cells(by_subj["Shanghai Dec 15"], zone)[:2],
                    ["2026-12-15", "All day"],
                )
                self.assertEqual(
                    routing.event_cells(by_subj["Two-day retreat"], zone)[:2],
                    ["2026-12-15", "All day through 2026-12-16"],
                )
                self.assertEqual(
                    len(by_subj["Shanghai Dec 15"].get("linked_actions", [])), 1
                )

                week_w = saved_week(
                    root, zone, datetime(2026, 12, 15, 12, 0, tzinfo=UTC), 0
                )
                by_day_w = {
                    d["date"]: [e["subject"] for e in d["events"]]
                    for d in week_w["days"]
                }
                self.assertEqual(by_day_w["2026-12-14"], ["London Dec 14"])
                self.assertEqual(
                    set(by_day_w["2026-12-15"]), {"Shanghai Dec 15", "Two-day retreat"}
                )
                self.assertEqual(by_day_w["2026-12-16"], ["Two-day retreat"])

                card_html = event_card(by_subj["Shanghai Dec 15"], "2026-12-15", zone)
                self.assertIn("All day", card_html)
                day_ev = day_event(
                    by_subj["Shanghai Dec 15"],
                    "2026-12-15",
                    zone,
                    datetime(2026, 12, 15, 12, 0, tzinfo=UTC),
                )
                self.assertEqual(day_ev["state"], "all-day")

                app = BrowserApp(
                    root, now=lambda: datetime(2026, 12, 14, 15, 0, tzinfo=UTC)
                )
                compact_days = {
                    d["date"]: [e["subject"] for e in d["events"]]
                    for d in compact(app)["days"]
                }
                self.assertEqual(compact_days["2026-12-14"], ["London Dec 14"])
                self.assertEqual(
                    set(compact_days["2026-12-15"]),
                    {"Shanghai Dec 15", "Two-day retreat"},
                )

                # Weekly letter must include Shanghai Dec 15 on 2026-12-15 (not dropped or shifted to Dec 14).
                next_w = letters.next_week(root, zone, "2026-12-13", "en")
                self.assertEqual(
                    {(d, s) for d, t, s in next_w["events"] if t == ""},
                    {
                        ("2026-12-14", "London Dec 14"),
                        ("2026-12-15", "Shanghai Dec 15"),
                        ("2026-12-15", "Two-day retreat"),
                    },
                )
        finally:
            inbox.close()

    def test_query_with_datetime_max_and_events_window_index(self):
        shanghai = ZoneInfo("Asia/Shanghai")
        self.store.add(
            {
                "subject": "London All Day",
                "all_day": True,
                "timezone": "Europe/London",
                "start": "2026-12-15",
                "end": "2026-12-16",
            }
        )
        self.store.add(event())

        # datetime.max must not raise OverflowError for either UTC or non-UTC start tz.
        for start in (
            datetime(2026, 1, 1, tzinfo=UTC),
            datetime(2026, 1, 1, tzinfo=shanghai),
            datetime.min.replace(tzinfo=UTC),
        ):
            rows = self.store.query(start, datetime.max.replace(tzinfo=UTC), limit=-1)
            self.assertEqual(
                {r["subject"] for r in rows}, {"London All Day", "Group meeting"}
            )

        # Unbounded query with a Dec 31 annual series reaches year 9999 without OverflowError.
        self.store.add(
            {
                "subject": "Year End",
                "all_day": True,
                "timezone": "Europe/London",
                "start": "2026-12-31",
                "end": "2027-01-01",
                "repeat": {"yearly": True, "start": "2026-12-31"},
            }
        )
        rows = self.store.query(
            datetime(9997, 1, 1, tzinfo=UTC), datetime.max.replace(tzinfo=UTC), limit=-1
        )
        self.assertEqual(
            [r["start"] for r in rows if r["subject"] == "Year End"],
            ["9997-12-31", "9998-12-31"],
        )

        # Verify SQLite uses the events_window index for the padded window query.
        plan = " ".join(
            row[3]
            for row in self.store.con.execute(
                "EXPLAIN QUERY PLAN SELECT id,source,revision,review,approved_json FROM events "
                "WHERE starts < ? AND ends > ? "
                "AND ((json_extract(approved_json, '$.all_day') IS NOT 1 AND starts < ? AND ends > ?) "
                "OR (json_extract(approved_json, '$.all_day') = 1 "
                "AND json_extract(approved_json, '$.start') <= ? "
                "AND json_extract(approved_json, '$.end') > ?))",
                (
                    1800000000.0,
                    1700000000.0,
                    1799827200.0,
                    1700172800.0,
                    "2026-12-15",
                    "2026-12-14",
                ),
            )
        )
        self.assertIn("events_window", plan)


class CommandTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)

    def tearDown(self):
        self.tmp.cleanup()

    def run_command(self, *args, stdin=""):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            old = sys.stdin
            sys.stdin = io.StringIO(stdin)
            try:
                code = main(
                    [
                        "--secretary-dir",
                        self.tmp.name,
                        "--db",
                        str(Path(self.tmp.name) / "calendar.sqlite"),
                        "--timezone",
                        "Europe/London",
                        *args,
                    ]
                )
            finally:
                sys.stdin = old
        return code, out.getvalue(), err.getvalue()

    def test_conversational_import_edit_and_read(self):
        code, out, _ = self.run_command(
            "--import-json",
            "-",
            stdin=json.dumps(
                {"source": "work", "events": [{"external_id": "abc", **event()}]}
            ),
        )
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(out)["new"], 1)
        _, out, _ = self.run_command("--from", "2026-10-10", "--json")
        imported = json.loads(out)[0]
        code, _, _ = self.run_command(
            "--update", imported["id"], "--event-json", '{"subject":"Team sync"}'
        )
        self.assertEqual(code, 2)
        code, _, _ = self.run_command(
            "--update",
            imported["id"],
            "--expect-revision",
            "1",
            "--event-json",
            '{"subject":"Team sync"}',
        )
        self.assertEqual(code, 0)
        _, out, _ = self.run_command("--from", "2026-10-10", "--json")
        self.assertEqual(json.loads(out)[0]["subject"], "Team sync")

    def test_invalid_flags_and_no_live_provider_fetch(self):
        for args in (
            ("--days", "0"),
            ("--event-json", "{}"),
            ("--limit", "501"),
            ("--offset", "-1"),
            ("--timezone", "Invalid/Zone"),
            ("--add", "--event-json", "null"),
        ):
            self.assertEqual(self.run_command(*args)[0], 2)
        self.assertFalse((Path(self.tmp.name) / "calendar.sqlite").exists())
        self.assertEqual(self.run_command("--json")[0], 2)
        self.assertFalse((Path(self.tmp.name) / "calendar.sqlite").exists())
        self.assertEqual(self.run_command("--init")[0], 0)
        code, out, _ = self.run_command("--json")
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(out), [])

    def test_cli_all_day_event_does_not_bleed_across_timezones(self):
        code, _, _ = self.run_command(
            "--add",
            "--event-json",
            json.dumps(
                {
                    "subject": "London Dec 14",
                    "all_day": True,
                    "timezone": "Europe/London",
                    "start": "2026-12-14",
                    "end": "2026-12-15",
                }
            ),
        )
        self.assertEqual(code, 0)
        code, out, _ = self.run_command(
            "--timezone",
            "Asia/Shanghai",
            "--from",
            "2026-12-15",
            "--days",
            "1",
            "--json",
        )
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(out), [])
        code, out, _ = self.run_command(
            "--timezone", "Asia/Shanghai", "--from", "2026-12-14", "--days", "1"
        )
        self.assertEqual(code, 0)
        self.assertIn("Mon 2026-12-14", out)
        self.assertIn("all day London Dec 14", out)

    def test_email_greetings_and_signoffs_are_stripped(self):
        from goodmorning.calendar.calendar_safety import clean_preparation

        raw = (
            "Hi all,\n"
            "At Irina's request, I'm cancelling this invite series. A new invitation has been sent through Teams.\n"
            "Best,\n"
            "Shenglong"
        )
        cleaned = clean_preparation(raw)
        self.assertNotIn("Hi all", cleaned)
        self.assertNotIn("Best,", cleaned)
        self.assertNotIn("Shenglong", cleaned)
        self.assertIn("A new invitation has been sent through Teams.", cleaned)


if __name__ == "__main__":
    unittest.main()
