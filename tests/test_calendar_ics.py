"""Published ICS feeds: Outlook-style content expands, applies to the schedule and reconciles removals."""

import contextlib
import io
import json
import socket
import sys
import tempfile
import unittest
from datetime import UTC, datetime, timedelta
from pathlib import Path
from unittest.mock import Mock, patch
from zoneinfo import ZoneInfo

from support import TEMP_ROOT

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.calendar import calendar_ics
from goodmorning.calendar import secretary_calendar as calendar
from goodmorning.calendar.calendar_store import CalendarStore

LONDON = ZoneInfo("Europe/London")
SERIES = "outlook-series-1"
FEED = "\r\n".join(
    [
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "BEGIN:VTIMEZONE",
        "TZID:GMT Standard Time",
        "BEGIN:STANDARD",
        "DTSTART:16010101T020000",
        "TZOFFSETFROM:+0100",
        "TZOFFSETTO:+0000",
        "END:STANDARD",
        "END:VTIMEZONE",
        # Weekly 11:00 London series across the end of summer time, one week skipped.
        "BEGIN:VEVENT",
        "UID:" + SERIES,
        "SUMMARY:Spatial discussion",
        "LOCATION:Teams",
        "DTSTART;TZID=GMT Standard Time:20261015T110000",
        "DTEND;TZID=GMT Standard Time:20261015T120000",
        "RRULE:FREQ=WEEKLY;BYDAY=TH;UNTIL=20261105T110000Z",
        "EXDATE;TZID=GMT Standard Time:20261029T110000",
        "END:VEVENT",
        # One occurrence moved to Friday.
        "BEGIN:VEVENT",
        "UID:" + SERIES,
        "RECURRENCE-ID;TZID=GMT Standard Time:20261022T110000",
        "SUMMARY:Spatial discussion (moved)",
        "DTSTART;TZID=GMT Standard Time:20261023T140000",
        "DTEND;TZID=GMT Standard Time:20261023T150000",
        "END:VEVENT",
        "BEGIN:VEVENT",
        "UID:single-utc",
        "SUMMARY:Call with\\, Jessica",
        "DESCRIPTION:Bring notes\\nand",
        "  the draft",
        "DTSTART:20261019T120000Z",
        "DTEND:20261019T130000Z",
        "END:VEVENT",
        "BEGIN:VEVENT",
        "UID:cancelled",
        "STATUS:CANCELLED",
        "SUMMARY:Catchup",
        "DTSTART;TZID=China Standard Time:20261020T170000",
        "DURATION:PT1H",
        "END:VEVENT",
        "BEGIN:VEVENT",
        "UID:holiday",
        "SUMMARY:Reading week",
        "DTSTART;VALUE=DATE:20261026",
        "DTEND;VALUE=DATE:20261027",
        "END:VEVENT",
        "BEGIN:VEVENT",
        "UID:old",
        "SUMMARY:Last year",
        "DTSTART:20251019T120000Z",
        "DTEND:20251019T130000Z",
        "END:VEVENT",
        "END:VCALENDAR",
        "",
    ]
)


class FeedTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "profile.md").write_text("timezone: Europe/London\n")
        self.store = CalendarStore(str(self.root / "calendar.sqlite"))
        self.addCleanup(self.store.close)
        self.start = datetime(2026, 10, 18, tzinfo=LONDON)

    def sync(self, feed=FEED):
        return calendar_ics.sync(
            self.store,
            "outlook",
            feed,
            self.start,
            self.start + timedelta(days=30),
            LONDON,
            "Europe/London",
            "test",
        )

    def raw(self):
        return {
            (r["external_id"], r["occurrence_id"]): json.loads(r["raw_json"])
            for r in self.store.con.execute("SELECT * FROM events")
        }

    def test_outlook_feed_expands_into_scheduled_occurrences(self):
        self.assertEqual(
            self.sync(), {"new": 6, "changed": 0, "unchanged": 0, "removed": 0}
        )
        raw = self.raw()
        series = sorted(
            (v["start"], v["status"], v["subject"])
            for (uid, _), v in raw.items()
            if uid == SERIES
        )
        self.assertEqual(
            series,
            [
                (
                    "2026-10-23T13:00:00+00:00",
                    "confirmed",
                    "Spatial discussion (moved)",
                ),
                (
                    "2026-10-29T11:00:00+00:00",
                    "cancelled",
                    "Spatial discussion",
                ),  # 11:00 GMT after summer time ends.
                ("2026-11-05T11:00:00+00:00", "confirmed", "Spatial discussion"),
            ],
        )
        single = raw["single-utc", ""]
        self.assertEqual(
            (single["subject"], single["notes"]),
            ("Call with, Jessica", "Bring notes\nand the draft"),
        )
        self.assertEqual(
            (raw["cancelled", ""]["status"], raw["cancelled", ""]["start"]),
            ("cancelled", "2026-10-20T09:00:00+00:00"),
        )
        self.assertEqual(
            (raw["holiday", ""]["all_day"], raw["holiday", ""]["start"]),
            (True, "2026-10-26"),
        )
        self.assertNotIn(("old", ""), raw)
        self.assertEqual(
            len(
                self.store.query(self.start, self.start + timedelta(days=30), limit=-1)
            ),
            4,
        )  # Cancelled ones stay off.

    def test_resync_keeps_identities_and_cancels_removed_events(self):
        self.sync()
        single = self.store.con.execute(
            "SELECT id,revision FROM events WHERE external_id='single-utc'"
        ).fetchone()
        self.assertEqual(
            self.sync(), {"new": 0, "changed": 0, "unchanged": 6, "removed": 0}
        )
        without = (
            FEED.replace("UID:single-utc", "UID:gone")
            .replace("T:20261019", "T:20251019")
            .replace("D:20261019", "D:20251019")
        )
        self.assertEqual(
            self.sync(without), {"new": 0, "changed": 1, "unchanged": 5, "removed": 1}
        )
        approved = self.store.get(single["id"])["approved"]
        # The cancellation keeps the event it removed, so briefings can name it.
        self.assertEqual(
            (approved["subject"], approved["status"], approved["start"]),
            ("Call with, Jessica", "cancelled", "2026-10-19T12:00:00+00:00"),
        )
        self.assertEqual(
            self.sync(without)["changed"], 0
        )  # An applied cancellation is not repeated.

    def test_unsupported_content_imports_nothing(self):
        for broken in (
            FEED.replace("China Standard Time", "Mars Standard Time"),
            FEED.replace("RRULE:FREQ=WEEKLY", "RRULE:FREQ=HOURLY"),
        ):
            with self.assertRaises(ValueError):
                self.sync(broken)
        self.assertEqual(self.store.stats()["total"], 0)

    def serve(self, body):
        if not hasattr(self, "_served_feeds"):
            self._served_feeds = {}
            patcher = patch.object(
                calendar_ics,
                "fetch",
                side_effect=lambda url: self._served_feeds[url],
            )
            patcher.start()
            self.addCleanup(patcher.stop)
        url = f"https://calendar.example.test/feed-{len(self._served_feeds) + 1}.ics"
        self._served_feeds[url] = body
        return url

    def test_cli_saves_the_link_after_a_successful_sync_and_briefings_refresh_it(self):
        self.store.close()
        url = self.serve(FEED)
        args = [
            "--secretary-dir",
            str(self.root),
            "--from",
            "2026-10-18",
            "--timezone",
            "Europe/London",
        ]
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(
                calendar.main(
                    args + ["--sync-ics", "--source", "outlook", "--ics-url", url]
                ),
                0,
            )
        self.assertEqual(json.loads(out.getvalue())["new"], 6)
        config = json.loads((self.root / "calendar.config.json").read_text())
        self.assertEqual((config["ics_url"], config["ics_source"]), (url, "outlook"))
        self.assertEqual(
            oct((self.root / "calendar.config.json").stat().st_mode & 0o777), "0o600"
        )
        self.assertEqual(
            calendar_ics.refresh(self.root, "2026-10-18", "gm"),
            {"new": 0, "changed": 0, "unchanged": 6, "removed": 0},
        )
        with patch.object(calendar_ics, "fetch", side_effect=OSError("offline")):
            self.assertEqual(
                calendar_ics.refresh(self.root, "2026-10-18", "gn"),
                {"unavailable": "OSError"},
            )

    def test_cli_without_a_saved_link_asks_for_one(self):
        self.store.close()
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            self.assertEqual(
                calendar.main(["--secretary-dir", str(self.root), "--sync-ics"]), 2
            )
        self.assertIn("--ics-url", err.getvalue())
        self.assertIsNone(calendar_ics.refresh(self.root, "2026-10-18", "gm"))

    def test_refresh_prefers_profile_timezone_over_stale_config_timezone(self):
        all_day_feed = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:allday-tz",
                "SUMMARY:Holiday",
                "DTSTART;VALUE=DATE:20261215",
                "DTEND;VALUE=DATE:20261216",
                "END:VEVENT",
                "END:VCALENDAR",
                "",
            ]
        )
        self.store.close()
        url = self.serve(all_day_feed)
        (self.root / "calendar.config.json").write_text(
            json.dumps(
                {"ics_url": url, "ics_source": "outlook", "timezone": "Europe/London"}
            )
        )
        (self.root / "profile.md").write_text("timezone: Asia/Shanghai\n")
        result = calendar_ics.refresh(self.root, "2026-12-15", "gm")
        self.assertEqual(result, {"new": 1, "changed": 0, "unchanged": 0, "removed": 0})
        store = CalendarStore(str(self.root / "calendar.sqlite"), readonly=True)
        try:
            row = store.con.execute(
                "SELECT raw_json FROM events WHERE external_id='allday-tz'"
            ).fetchone()
            self.assertEqual(json.loads(row["raw_json"])["timezone"], "Asia/Shanghai")
        finally:
            store.close()

        # CLI --sync-ics without --timezone or --config agrees with refresh() and prefers profile.md.
        cli_feed = all_day_feed.replace("UID:allday-tz", "UID:allday-cli")
        cli_url = self.serve(cli_feed)
        (self.root / "calendar.config.json").write_text(
            json.dumps(
                {
                    "ics_url": cli_url,
                    "ics_source": "cli-check",
                    "timezone": "Europe/London",
                }
            )
        )
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = calendar.main(
                [
                    "--secretary-dir",
                    str(self.root),
                    "--from",
                    "2026-12-15",
                    "--sync-ics",
                ]
            )
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(out.getvalue())["new"], 1)
        store = CalendarStore(str(self.root / "calendar.sqlite"), readonly=True)
        try:
            row = store.con.execute(
                "SELECT raw_json FROM events WHERE external_id='allday-cli'"
            ).fetchone()
            self.assertEqual(json.loads(row["raw_json"])["timezone"], "Asia/Shanghai")
        finally:
            store.close()

        # Explicit --config still honors that config file's timezone ahead of profile.md.
        explicit_cfg = self.root / "explicit.json"
        explicit_url = self.serve(
            all_day_feed.replace("UID:allday-tz", "UID:allday-explicit")
        )
        explicit_cfg.write_text(
            json.dumps(
                {
                    "ics_url": explicit_url,
                    "ics_source": "explicit-check",
                    "timezone": "Europe/London",
                }
            )
        )
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = calendar.main(
                [
                    "--secretary-dir",
                    str(self.root),
                    "--config",
                    str(explicit_cfg),
                    "--from",
                    "2026-12-15",
                    "--sync-ics",
                ]
            )
        self.assertEqual(code, 0)
        store = CalendarStore(str(self.root / "calendar.sqlite"), readonly=True)
        try:
            row = store.con.execute(
                "SELECT raw_json FROM events WHERE external_id='allday-explicit'"
            ).fetchone()
            self.assertEqual(json.loads(row["raw_json"])["timezone"], "Europe/London")
        finally:
            store.close()

        # Falls back to calendar.config.json timezone when profile.md has no timezone (for new events),
        # while unchanged existing all-day events preserve their stored timezone with no churn.
        (self.root / "profile.md").write_text("city: London, GB\n")
        fallback_feed = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:allday-tz",
                "SUMMARY:Holiday",
                "DTSTART;VALUE=DATE:20261215",
                "DTEND;VALUE=DATE:20261216",
                "END:VEVENT",
                "BEGIN:VEVENT",
                "UID:allday-fallback",
                "SUMMARY:Fallback Holiday",
                "DTSTART;VALUE=DATE:20261216",
                "DTEND;VALUE=DATE:20261217",
                "END:VEVENT",
                "END:VCALENDAR",
                "",
            ]
        )
        (self.root / "calendar.config.json").write_text(
            json.dumps(
                {
                    "ics_url": self.serve(fallback_feed),
                    "ics_source": "outlook",
                    "timezone": "Europe/London",
                }
            )
        )
        result = calendar_ics.refresh(self.root, "2026-12-15", "gn")
        self.assertEqual(result, {"new": 1, "changed": 0, "unchanged": 1, "removed": 0})
        store = CalendarStore(str(self.root / "calendar.sqlite"), readonly=True)
        try:
            rows = {
                r["external_id"]: json.loads(r["raw_json"])["timezone"]
                for r in store.con.execute(
                    "SELECT external_id, raw_json FROM events WHERE source='outlook'"
                )
            }
            self.assertEqual(rows["allday-tz"], "Asia/Shanghai")
            self.assertEqual(rows["allday-fallback"], "Europe/London")
        finally:
            store.close()

    def test_recurring_all_day_series_preserves_identities_across_timezones(self):
        from goodmorning.records.display import wording

        shanghai = ZoneInfo("Asia/Shanghai")
        new_york = ZoneInfo("America/New_York")
        series_feed = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:allday-series",
                "SUMMARY:Focus day",
                "DTSTART;VALUE=DATE:20261214",
                "DTEND;VALUE=DATE:20261215",
                "RRULE:FREQ=WEEKLY;COUNT=3",
                "END:VEVENT",
                "BEGIN:VEVENT",
                "UID:allday-series",
                "RECURRENCE-ID;VALUE=DATE:20261221",
                "SUMMARY:Focus day (moved)",
                "DTSTART;VALUE=DATE:20261222",
                "DTEND;VALUE=DATE:20261223",
                "END:VEVENT",
                "END:VCALENDAR",
                "",
            ]
        )

        first = calendar_ics.sync(
            self.store,
            "outlook",
            series_feed,
            datetime(2026, 12, 14, tzinfo=LONDON),
            datetime(2027, 1, 13, tzinfo=LONDON),
            LONDON,
            "Europe/London",
            "test",
        )
        self.assertEqual(first, {"new": 3, "changed": 0, "unchanged": 0, "removed": 0})
        initial_rows = {
            r["occurrence_id"]: dict(r)
            for r in self.store.con.execute(
                "SELECT id, occurrence_id, revision FROM events WHERE source='outlook'"
            )
        }
        self.assertEqual(set(initial_rows), {"2026-12-14", "2026-12-21", "2026-12-28"})

        # Save notice and custom display wording on an occurrence, and rewrite occurrence_ids
        # to legacy London microsecond timestamps to test in-place migration.
        target_id = initial_rows["2026-12-21"]["id"]
        words = {
            lang: {"morning": {"title": title, "detail": ""}, "schedule": title}
            for lang, title in (("en", "Moved focus"), ("zh", "调整后的专注日"))
        }
        self.store.change(
            target_id, "update", 1, {"notice": {"morning": 2}, "display": words}
        )
        with self.store.con:
            for day_str, info in initial_rows.items():
                legacy_occ = str(
                    int(
                        datetime.fromisoformat(day_str)
                        .replace(tzinfo=LONDON)
                        .astimezone(UTC)
                        .timestamp()
                        * 1_000_000
                    )
                )
                self.store.con.execute(
                    "UPDATE events SET occurrence_id=? WHERE id=?",
                    (legacy_occ, info["id"]),
                )

        # Re-sync unchanged feed in Shanghai, then New York: legacy IDs migrate in place,
        # no duplicates/cancellations/churn, and events.id + notice + display stay intact.
        for tz, tzname in ((shanghai, "Asia/Shanghai"), (new_york, "America/New_York")):
            res = calendar_ics.sync(
                self.store,
                "outlook",
                series_feed,
                datetime(2026, 12, 14, tzinfo=tz),
                datetime(2027, 1, 13, tzinfo=tz),
                tz,
                tzname,
                "test",
            )
            self.assertEqual(
                res, {"new": 0, "changed": 0, "unchanged": 3, "removed": 0}
            )
            after_rows = {
                r["occurrence_id"]: dict(r)
                for r in self.store.con.execute(
                    "SELECT id, occurrence_id, revision FROM events WHERE source='outlook'"
                )
            }
            self.assertEqual(
                {k: v["id"] for k, v in after_rows.items()},
                {k: v["id"] for k, v in initial_rows.items()},
            )
            shown = self.store.get(target_id)
            self.assertEqual(shown["revision"], 2)
            self.assertEqual(shown["approved"]["notice"], {"morning": 2})
            self.assertEqual(
                wording(shown["approved"], "event", "morning", "en")["title"],
                "Moved focus",
            )

        # A real field edit updates normally while preserving events.id and notice.
        edited_feed = series_feed.replace("Focus day (moved)", "Focus day (updated)")
        edited = calendar_ics.sync(
            self.store,
            "outlook",
            edited_feed,
            datetime(2026, 12, 14, tzinfo=new_york),
            datetime(2027, 1, 13, tzinfo=new_york),
            new_york,
            "America/New_York",
            "test",
        )
        self.assertEqual(edited, {"new": 0, "changed": 1, "unchanged": 2, "removed": 0})
        shown = self.store.get(target_id)
        self.assertEqual(shown["approved"]["subject"], "Focus day (updated)")
        self.assertEqual(shown["approved"]["timezone"], "America/New_York")
        self.assertEqual(shown["approved"]["notice"], {"morning": 2})

    def test_sync_reconciles_all_day_cancellations_across_timezones(self):
        shanghai = ZoneInfo("Asia/Shanghai")
        dec_feed = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:dec14",
                "SUMMARY:Dec 14",
                "DTSTART;VALUE=DATE:20261214",
                "DTEND;VALUE=DATE:20261215",
                "END:VEVENT",
                "BEGIN:VEVENT",
                "UID:dec15",
                "SUMMARY:Dec 15",
                "DTSTART;VALUE=DATE:20261215",
                "DTEND;VALUE=DATE:20261216",
                "END:VEVENT",
                "BEGIN:VEVENT",
                "UID:jan14",
                "SUMMARY:Jan 14",
                "DTSTART;VALUE=DATE:20270114",
                "DTEND;VALUE=DATE:20270115",
                "END:VEVENT",
                "END:VCALENDAR",
                "",
            ]
        )

        # 1) Eastward: sync Dec 14 + Dec 15 while in London, then move to Shanghai on Dec 15 with Dec 15 removed.
        # Dec 14 is before the Shanghai [Dec 15, Jan 14) window and must NOT be cancelled; Dec 15 IS cancelled.
        calendar_ics.sync(
            self.store,
            "outlook",
            dec_feed,
            datetime(2026, 12, 14, tzinfo=LONDON),
            datetime(2027, 1, 13, tzinfo=LONDON),
            LONDON,
            "Europe/London",
            "test",
        )
        without_dec15 = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:dec14",
                "SUMMARY:Dec 14",
                "DTSTART;VALUE=DATE:20261214",
                "DTEND;VALUE=DATE:20261215",
                "END:VEVENT",
                "END:VCALENDAR",
                "",
            ]
        )
        east = calendar_ics.sync(
            self.store,
            "outlook",
            without_dec15,
            datetime(2026, 12, 15, tzinfo=shanghai),
            datetime(2027, 1, 14, tzinfo=shanghai),
            shanghai,
            "Asia/Shanghai",
            "test",
        )
        self.assertEqual(east["removed"], 1)
        by_uid = {
            r["external_id"]: json.loads(r["approved_json"])
            for r in self.store.con.execute(
                "SELECT external_id, approved_json FROM events WHERE source='outlook'"
            )
        }
        self.assertEqual(by_uid["dec14"]["status"], "confirmed")
        self.assertEqual(by_uid["dec15"]["status"], "cancelled")

        # 2) Westward: sync Dec 15 + Jan 14 while in Shanghai, then move to London on Dec 15 ([Dec 15, Jan 14))
        # with Dec 15 removed and Jan 14 still in feed (outside London's window).
        # Jan 14 must NOT be falsely cancelled; Dec 15 IS cancelled.
        calendar_ics.sync(
            self.store,
            "west",
            dec_feed,
            datetime(2026, 12, 15, tzinfo=shanghai),
            datetime(2027, 1, 16, tzinfo=shanghai),
            shanghai,
            "Asia/Shanghai",
            "test",
        )
        west_feed = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:jan14",
                "SUMMARY:Jan 14",
                "DTSTART;VALUE=DATE:20270114",
                "DTEND;VALUE=DATE:20270115",
                "END:VEVENT",
                "END:VCALENDAR",
                "",
            ]
        )
        west = calendar_ics.sync(
            self.store,
            "west",
            west_feed,
            datetime(2026, 12, 15, tzinfo=LONDON),
            datetime(2027, 1, 14, tzinfo=LONDON),
            LONDON,
            "Europe/London",
            "test",
        )
        self.assertEqual(west["removed"], 1)
        by_uid_west = {
            r["external_id"]: json.loads(r["approved_json"])
            for r in self.store.con.execute(
                "SELECT external_id, approved_json FROM events WHERE source='west'"
            )
        }
        self.assertEqual(by_uid_west["dec15"]["status"], "cancelled")
        self.assertEqual(by_uid_west["jan14"]["status"], "confirmed")

    def test_cancelled_legacy_occurrence_reappearing_and_atomic_sync_rollback(self):
        shanghai = ZoneInfo("Asia/Shanghai")
        santiago = ZoneInfo("America/Santiago")
        series_feed = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:reappear-series",
                "SUMMARY:Weekly check",
                "DTSTART;VALUE=DATE:20261214",
                "DTEND;VALUE=DATE:20261215",
                "RRULE:FREQ=WEEKLY;COUNT=2",
                "END:VEVENT",
                "END:VCALENDAR",
                "",
            ]
        )
        empty_feed = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n"

        # Import in London, convert occurrence_ids to legacy microsecond timestamps, then cancel via empty feed.
        calendar_ics.sync(
            self.store,
            "outlook",
            series_feed,
            datetime(2026, 12, 14, tzinfo=LONDON),
            datetime(2027, 1, 13, tzinfo=LONDON),
            LONDON,
            "Europe/London",
            "test",
        )
        original = {
            r["occurrence_id"]: r["id"]
            for r in self.store.con.execute(
                "SELECT id, occurrence_id FROM events WHERE source='outlook'"
            )
        }
        self.store.change(
            original["2026-12-14"], "update", 1, {"notice": {"morning": 1}}, "test"
        )
        legacy_by_day = {}
        with self.store.con:
            for day_str, eid in original.items():
                legacy_occ = str(
                    int(
                        datetime.fromisoformat(day_str)
                        .replace(tzinfo=LONDON)
                        .astimezone(UTC)
                        .timestamp()
                        * 1_000_000
                    )
                )
                legacy_by_day[day_str] = legacy_occ
                self.store.con.execute(
                    "UPDATE events SET occurrence_id=? WHERE id=?", (legacy_occ, eid)
                )

        # Cancel while still using legacy numeric IDs (raw_json becomes bare {"status":"cancelled"}).
        cancelled = calendar_ics.sync(
            self.store,
            "outlook",
            empty_feed,
            datetime(2026, 12, 14, tzinfo=LONDON),
            datetime(2027, 1, 13, tzinfo=LONDON),
            LONDON,
            "Europe/London",
            "test",
        )
        self.assertEqual(cancelled["removed"], 2)

        # If import_events fails, legacy occurrence_id migrations must roll back atomically.
        with (
            patch.object(self.store, "import_events", side_effect=ValueError("boom")),
            self.assertRaisesRegex(ValueError, "boom"),
        ):
            calendar_ics.sync(
                self.store,
                "outlook",
                series_feed,
                datetime(2026, 12, 14, tzinfo=shanghai),
                datetime(2027, 1, 13, tzinfo=shanghai),
                shanghai,
                "Asia/Shanghai",
                "test",
            )
        still_legacy = {
            r["id"]: r["occurrence_id"]
            for r in self.store.con.execute(
                "SELECT id, occurrence_id FROM events WHERE source='outlook'"
            )
        }
        self.assertEqual(
            still_legacy,
            {original[d]: legacy_by_day[d] for d in original},
        )

        # Now re-sync in Shanghai: cancelled legacy rows reconcile back to their original event IDs and notice.
        restored = calendar_ics.sync(
            self.store,
            "outlook",
            series_feed,
            datetime(2026, 12, 14, tzinfo=shanghai),
            datetime(2027, 1, 13, tzinfo=shanghai),
            shanghai,
            "Asia/Shanghai",
            "test",
        )
        self.assertEqual(
            restored, {"new": 0, "changed": 2, "unchanged": 0, "removed": 0}
        )
        after = {
            r["occurrence_id"]: r["id"]
            for r in self.store.con.execute(
                "SELECT id, occurrence_id FROM events WHERE source='outlook'"
            )
        }
        self.assertEqual(after, original)
        self.assertEqual(
            self.store.get(original["2026-12-14"])["approved"]["notice"], {"morning": 1}
        )

        # Daily all-day series must not drop a day whose local midnight is skipped by DST (America/Santiago 2026-09-06).
        dst_feed = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:santiago-daily",
                "SUMMARY:Daily",
                "DTSTART;VALUE=DATE:20260905",
                "DTEND;VALUE=DATE:20260906",
                "RRULE:FREQ=DAILY;COUNT=3",
                "END:VEVENT",
                "END:VCALENDAR",
                "",
            ]
        )
        found = calendar_ics.events(
            dst_feed,
            datetime(2026, 9, 5, tzinfo=santiago),
            datetime(2026, 9, 10, tzinfo=santiago),
            santiago,
        )
        self.assertEqual(
            [item.occurrence_id for item in found],
            ["2026-09-05", "2026-09-06", "2026-09-07"],
        )

    def test_fetch_requires_public_https_pins_ip_and_validates_redirects(self):
        import gzip

        for bad_url in (
            "http://calendar.example.test/a.ics",
            "file:///etc/passwd",
            "https://user:pass@calendar.example.test/a.ics",
            "https://:secret@calendar.example.test/a.ics",
            "https://calendar.example.test:8443/a.ics",
            "https://8.8.8.8/a.ics",
            "https://[2001:4860:4860::8888]/a.ics",
            "https://[::ffff:8.8.8.8]/a.ics",
        ):
            with (
                self.subTest(url=bad_url),
                patch.object(calendar_ics.socket, "getaddrinfo") as resolve,
                self.assertRaises(ValueError),
            ):
                calendar_ics.public_target(bad_url)
            resolve.assert_not_called()
        for addr in (
            "127.0.0.1",
            "10.0.0.2",
            "169.254.169.254",
            "192.168.1.2",
            "224.0.0.1",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:8.8.8.8",
        ):
            answer = [(socket.AF_INET, socket.SOCK_STREAM, 6, "", (addr, 443))]
            with (
                self.subTest(addr=addr),
                patch.object(calendar_ics.socket, "getaddrinfo", return_value=answer),
                self.assertRaises(ValueError),
            ):
                calendar_ics.public_target("https://calendar.example.test/a.ics")

        public_answer = [
            (socket.AF_INET6, socket.SOCK_STREAM, 6, "", ("2606:2800:220:1::1", 443)),
            (socket.AF_INET, socket.SOCK_STREAM, 6, "", ("93.184.216.34", 443)),
        ]
        # Multi-IP fallback: PinnedHTTPS falls back to the next validated IP when IPv6 connect fails.
        fake_sock = Mock()
        wrapped_sock = Mock()
        with (
            patch.object(
                calendar_ics.socket,
                "create_connection",
                side_effect=[OSError("ENETUNREACH"), fake_sock],
            ) as dial,
            patch.object(
                calendar_ics.ssl,
                "create_default_context",
                return_value=Mock(wrap_socket=Mock(return_value=wrapped_sock)),
            ),
        ):
            pinned = calendar_ics.PinnedHTTPS(
                "calendar.example.test", ["2606:2800:220:1::1", "93.184.216.34"], 8
            )
            pinned.connect()
            self.assertEqual(
                [call.args[0] for call in dial.call_args_list],
                [("2606:2800:220:1::1", 443), ("93.184.216.34", 443)],
            )
            self.assertIs(pinned.sock, wrapped_sock)

        # Redirect to private/non-HTTPS host is blocked before any second connection opens.
        redir = Mock(status=302)
        redir.getheader.side_effect = lambda name, default=None: (
            "http://127.0.0.1/private.ics" if name == "Location" else default
        )
        conn = Mock()
        conn.getresponse.return_value = redir
        with (
            patch.object(
                calendar_ics.socket, "getaddrinfo", return_value=public_answer
            ),
            patch.object(calendar_ics, "PinnedHTTPS", return_value=conn) as ctor,
        ):
            with self.assertRaises(ValueError):
                calendar_ics.fetch("https://calendar.example.test/a.ics")
            self.assertEqual(ctor.call_count, 1)
            self.assertEqual(
                ctor.call_args.args[:2],
                ("calendar.example.test", ["2606:2800:220:1::1", "93.184.216.34"]),
            )

        # Redirect chains exceeding MAX_REDIRECTS fail cleanly.
        loop_resp = Mock(status=302)
        loop_resp.getheader.side_effect = lambda name, default=None: (
            "https://calendar.example.test/next.ics" if name == "Location" else default
        )
        loop_conn = Mock()
        loop_conn.getresponse.return_value = loop_resp
        with (
            patch.object(
                calendar_ics.socket, "getaddrinfo", return_value=public_answer
            ),
            patch.object(calendar_ics, "PinnedHTTPS", return_value=loop_conn) as ctor,
        ):
            with self.assertRaises(ValueError):
                calendar_ics.fetch("https://calendar.example.test/a.ics")
            self.assertEqual(ctor.call_count, calendar_ics.MAX_REDIRECTS + 1)

        # Valid public HTTPS redirect followed and pinned.
        ok_resp = Mock(status=200)
        ok_resp.getheader.return_value = None
        ok_resp.read.return_value = b"BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n"
        hop_resp = Mock(status=301)
        hop_resp.getheader.side_effect = lambda name, default=None: (
            "/final.ics" if name == "Location" else default
        )
        c1, c2 = Mock(), Mock()
        c1.getresponse.return_value = hop_resp
        c2.getresponse.return_value = ok_resp
        with (
            patch.object(
                calendar_ics.socket, "getaddrinfo", return_value=public_answer
            ),
            patch.object(calendar_ics, "PinnedHTTPS", side_effect=[c1, c2]) as ctor,
        ):
            self.assertIn(
                "BEGIN:VCALENDAR",
                calendar_ics.fetch("https://calendar.example.test/a.ics"),
            )
            self.assertEqual(ctor.call_count, 2)

        # Gzip-encoded ICS feed decompresses cleanly.
        gz_payload = gzip.compress(
            b"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n"
        )
        gz_resp = Mock(status=200)
        gz_resp.getheader.side_effect = lambda name, default=None: (
            "gzip" if name == "Content-Encoding" else default
        )
        gz_resp.read.side_effect = io.BytesIO(gz_payload).read
        gz_conn = Mock()
        gz_conn.getresponse.return_value = gz_resp
        with (
            patch.object(
                calendar_ics.socket, "getaddrinfo", return_value=public_answer
            ),
            patch.object(calendar_ics, "PinnedHTTPS", return_value=gz_conn),
        ):
            self.assertIn(
                "BEGIN:VCALENDAR",
                calendar_ics.fetch("https://calendar.example.test/icloud.ics"),
            )

        # Gzip bomb exceeding MAX_BYTES decompressed is rejected without blowing memory.
        bomb_payload = gzip.compress(b"A" * 2048)
        bomb_resp = Mock(status=200)
        bomb_resp.getheader.side_effect = lambda name, default=None: (
            "gzip" if name == "Content-Encoding" else default
        )
        bomb_resp.read.side_effect = io.BytesIO(bomb_payload).read
        bomb_conn = Mock()
        bomb_conn.getresponse.return_value = bomb_resp
        with (
            patch.object(calendar_ics, "MAX_BYTES", 512),
            patch.object(
                calendar_ics.socket, "getaddrinfo", return_value=public_answer
            ),
            patch.object(calendar_ics, "PinnedHTTPS", return_value=bomb_conn),
            self.assertRaisesRegex(ValueError, "too large"),
        ):
            calendar_ics.fetch("https://calendar.example.test/bomb.ics")

        # Concatenated 2-member gzip stream decompresses both members intact.
        concat_payload = gzip.compress(
            b"BEGIN:VCALENDAR\r\nVERSION:2.0\r\n"
        ) + gzip.compress(
            b"BEGIN:VEVENT\r\nUID:m2\r\nSUMMARY:Second member\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
        )
        concat_resp = Mock(status=200)
        concat_resp.getheader.side_effect = lambda name, default=None: (
            "gzip" if name == "Content-Encoding" else default
        )
        concat_resp.read.side_effect = io.BytesIO(concat_payload).read
        concat_conn = Mock()
        concat_conn.getresponse.return_value = concat_resp
        with (
            patch.object(
                calendar_ics.socket, "getaddrinfo", return_value=public_answer
            ),
            patch.object(calendar_ics, "PinnedHTTPS", return_value=concat_conn),
        ):
            fetched = calendar_ics.fetch("https://calendar.example.test/multi.ics")
            self.assertIn("BEGIN:VCALENDAR", fetched)
            self.assertIn("UID:m2", fetched)
            self.assertIn("END:VCALENDAR", fetched)

        # Truncated gzip stream (single member or second member) is rejected cleanly.
        for label, broken_gz in (
            ("truncated-single", gz_payload[:-8]),
            (
                "truncated-second",
                gzip.compress(b"BEGIN:VCALENDAR\r\n") + gz_payload[:-8],
            ),
        ):
            trunc_resp = Mock(status=200)
            trunc_resp.getheader.side_effect = lambda name, default=None: (
                "gzip" if name == "Content-Encoding" else default
            )
            trunc_resp.read.side_effect = io.BytesIO(broken_gz).read
            trunc_conn = Mock()
            trunc_conn.getresponse.return_value = trunc_resp
            with (
                self.subTest(case=label),
                patch.object(
                    calendar_ics.socket, "getaddrinfo", return_value=public_answer
                ),
                patch.object(calendar_ics, "PinnedHTTPS", return_value=trunc_conn),
                self.assertRaisesRegex(ValueError, "gzip"),
            ):
                calendar_ics.fetch("https://calendar.example.test/trunc.ics")

        # Non-VCALENDAR or truncated/unbalanced ICS bodies are rejected so sync() cannot wipe events.
        for label, bad_body in (
            ("html", b"<html><body>sign in</body></html>"),
            ("missing-end-vcalendar", b"BEGIN:VCALENDAR\r\nVERSION:2.0\r\n"),
            (
                "unclosed-vevent",
                b"BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:cut\r\nEND:VCALENDAR\r\n",
            ),
            (
                "truncated-mid-vevent",
                b"BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:cut\r\nSUMMARY:Half",
            ),
        ):
            bad_resp = Mock(status=200)
            bad_resp.getheader.return_value = None
            bad_resp.read.return_value = bad_body
            bad_conn = Mock()
            bad_conn.getresponse.return_value = bad_resp
            with (
                self.subTest(case=label),
                patch.object(
                    calendar_ics.socket, "getaddrinfo", return_value=public_answer
                ),
                patch.object(calendar_ics, "PinnedHTTPS", return_value=bad_conn),
                self.assertRaisesRegex(ValueError, "not a valid ICS calendar"),
            ):
                calendar_ics.fetch("https://calendar.example.test/bad.ics")

    def test_negative_duration_and_nested_valarm_do_not_corrupt_events(self):
        self.assertEqual(calendar_ics.duration("-PT15M"), timedelta(minutes=-15))
        self.assertEqual(calendar_ics.duration("+PT30M"), timedelta(minutes=30))
        bad_duration = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:neg-dur",
                "SUMMARY:Broken",
                "DTSTART:20261019T120000Z",
                "DURATION:-PT1H",
                "END:VEVENT",
                "END:VCALENDAR",
            ]
        )
        with self.assertRaises(ValueError):
            calendar_ics.events(
                bad_duration, self.start, self.start + timedelta(days=30), LONDON
            )

        with_alarm = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:has-alarm",
                "BEGIN:VALARM",
                "ACTION:DISPLAY",
                "SUMMARY:Alarm summary should be ignored",
                "DESCRIPTION:Alarm description should be ignored",
                "DURATION:-PT15M",
                "TRIGGER:-PT15M",
                "END:VALARM",
                "DTSTART:20261019T120000Z",
                "DTEND:20261019T130000Z",
                "SUMMARY:Real meeting",
                "DESCRIPTION:Real notes",
                "END:VEVENT",
                "END:VCALENDAR",
            ]
        )
        found = calendar_ics.events(
            with_alarm, self.start, self.start + timedelta(days=30), LONDON
        )
        self.assertEqual(len(found), 1)
        self.assertEqual(found[0].subject, "Real meeting")
        self.assertEqual(found[0].notes, "Real notes")

    def test_component_whitespace_normalized_between_validator_and_parser(self):
        feed = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT ",
                "UID:ws-event",
                "DTSTART:20261019T120000Z",
                "DTEND:20261019T130000Z",
                "SUMMARY:Padded component",
                "END:VEVENT ",
                "END:VCALENDAR",
            ]
        )
        calendar_ics._validate_ics(feed)
        found = calendar_ics.events(
            feed, self.start, self.start + timedelta(days=30), LONDON
        )
        self.assertEqual(len(found), 1)
        self.assertEqual(found[0].subject, "Padded component")

    def test_recurring_utc_duration_across_dst_and_duplicate_non_recurring_uids(self):
        # Master starts on UK fall-back night 2026-10-25 00:30 BST (+01:00) to 02:30 GMT (+00:00) = 3h real UTC duration.
        feed = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:overnight-dst",
                "SUMMARY:Overnight shift",
                "DTSTART;TZID=Europe/London:20261025T003000",
                "DTEND;TZID=Europe/London:20261025T023000",
                "RRULE:FREQ=WEEKLY;COUNT=2",
                "END:VEVENT",
                "BEGIN:VEVENT",
                "UID:dup-uid",
                "SEQUENCE:2",
                "SUMMARY:Higher sequence wins",
                "DTSTART:20261026T100000Z",
                "DTEND:20261026T110000Z",
                "END:VEVENT",
                "BEGIN:VEVENT",
                "UID:dup-uid",
                "SEQUENCE:1",
                "SUMMARY:Stale lower sequence",
                "DTSTART:20261026T120000Z",
                "DTEND:20261026T130000Z",
                "END:VEVENT",
                "BEGIN:VEVENT",
                "UID:dup-tie",
                "SUMMARY:First tie",
                "DTSTART:20261027T100000Z",
                "DTEND:20261027T110000Z",
                "END:VEVENT",
                "BEGIN:VEVENT",
                "UID:dup-tie",
                "SUMMARY:Last write wins on tie",
                "DTSTART:20261027T140000Z",
                "DTEND:20261027T150000Z",
                "END:VEVENT",
                "END:VCALENDAR",
            ]
        )
        start = datetime(2026, 10, 24, tzinfo=LONDON)
        end = datetime(2026, 11, 5, tzinfo=LONDON)
        found = calendar_ics.events(feed, start, end, LONDON)
        shifts = [e for e in found if e.external_id == "overnight-dst"]
        self.assertEqual(len(shifts), 2)
        # Second occurrence on 2026-11-01 (GMT) must keep the 3h UTC duration (00:30..03:30 GMT).
        self.assertEqual(
            shifts[1].end.astimezone(UTC) - shifts[1].start.astimezone(UTC),
            timedelta(hours=3),
        )
        # Duplicate non-recurring UIDs deduplicate cleanly without aborting sync.
        res = calendar_ics.sync(
            self.store, "outlook", feed, start, end, LONDON, "Europe/London", "test"
        )
        self.assertEqual(res["new"], 4)
        by_uid = {
            e.external_id: e.subject for e in found if e.external_id.startswith("dup-")
        }
        self.assertEqual(
            by_uid,
            {"dup-uid": "Higher sequence wins", "dup-tie": "Last write wins on tie"},
        )

    def test_spring_forward_overnight_duration_and_nonexistent_local_times(self):
        ny = ZoneInfo("America/New_York")
        # 1) Overnight recurring event starting Sat 22:30 EST with 25h elapsed duration ends Mon 00:30 EDT.
        # Querying from Mon 2026-03-09 00:00 EDT must keep this overlapping occurrence and not cancel it on resync.
        overnight_feed = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:ny-overnight",
                "SUMMARY:Weekend on-call",
                "DTSTART;TZID=America/New_York:20260228T223000",
                "DTEND;TZID=America/New_York:20260301T233000",
                "RRULE:FREQ=WEEKLY",
                "END:VEVENT",
                "END:VCALENDAR",
            ]
        )
        s1 = datetime(2026, 3, 7, 0, 0, tzinfo=ny)
        res1 = calendar_ics.sync(
            self.store,
            "nycal",
            overnight_feed,
            s1,
            s1 + timedelta(days=7),
            ny,
            "America/New_York",
            "test",
        )
        self.assertGreaterEqual(res1["new"], 1)
        s2 = datetime(2026, 3, 9, 0, 0, tzinfo=ny)
        found = calendar_ics.events(overnight_feed, s2, s2 + timedelta(days=2), ny)
        self.assertEqual(len(found), 1)
        self.assertEqual(found[0].start.isoformat(), "2026-03-07T22:30:00-05:00")
        self.assertEqual(found[0].end.isoformat(), "2026-03-09T00:30:00-04:00")
        res2 = calendar_ics.sync(
            self.store,
            "nycal",
            overnight_feed,
            s2,
            s2 + timedelta(days=2),
            ny,
            "America/New_York",
            "test",
        )
        self.assertEqual(res2["removed"], 0)

        # 2) Explicit DURATION:PT2H across spring-forward preserves 2 elapsed hours on both Mar 8 and Mar 9,
        # and a nonexistent 02:30-03:15 event on Mar 8 does not abort valid events in the same feed.
        dst_feed = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:pt2h-series",
                "SUMMARY:Night maintenance",
                "DTSTART;TZID=America/New_York:20260308T013000",
                "DURATION:PT2H",
                "RRULE:FREQ=DAILY;COUNT=2",
                "END:VEVENT",
                "BEGIN:VEVENT",
                "UID:p1d-series",
                "SUMMARY:Day pass",
                "DTSTART;TZID=America/New_York:20260307T100000",
                "DURATION:P1D",
                "RRULE:FREQ=DAILY;COUNT=2",
                "END:VEVENT",
                "BEGIN:VEVENT",
                "UID:gap-event",
                "SUMMARY:Spring gap meeting",
                "DTSTART;TZID=America/New_York:20260308T023000",
                "DTEND;TZID=America/New_York:20260308T031500",
                "END:VEVENT",
                "BEGIN:VEVENT",
                "UID:valid-neighbor",
                "SUMMARY:Monday standup",
                "DTSTART;TZID=America/New_York:20260309T090000",
                "DTEND;TZID=America/New_York:20260309T093000",
                "END:VEVENT",
                "END:VCALENDAR",
            ]
        )
        evs = calendar_ics.events(
            dst_feed,
            datetime(2026, 3, 7, 0, 0, tzinfo=ny),
            datetime(2026, 3, 10, 0, 0, tzinfo=ny),
            ny,
        )
        pt2h = [e for e in evs if e.external_id == "pt2h-series"]
        self.assertEqual(len(pt2h), 2)
        self.assertEqual(
            [e.end.astimezone(UTC) - e.start.astimezone(UTC) for e in pt2h],
            [timedelta(hours=2), timedelta(hours=2)],
        )
        self.assertEqual(pt2h[0].end.isoformat(), "2026-03-08T04:30:00-04:00")
        self.assertEqual(pt2h[1].end.isoformat(), "2026-03-09T03:30:00-04:00")
        p1d = [e for e in evs if e.external_id == "p1d-series"]
        self.assertEqual(p1d[0].end.isoformat(), "2026-03-08T10:00:00-04:00")
        self.assertEqual(p1d[1].end.isoformat(), "2026-03-09T10:00:00-04:00")
        gap = [e for e in evs if e.external_id == "gap-event"]
        self.assertEqual(len(gap), 1)
        self.assertGreater(gap[0].end.astimezone(UTC), gap[0].start.astimezone(UTC))
        self.assertTrue(any(e.external_id == "valid-neighbor" for e in evs))

        # 3) Recurring DAILY event whose DTSTART falls in the spring-forward gap (02:30)
        # must keep later valid days (Mar 9, Mar 10) at 02:30 rather than shifting them to 03:30.
        gap_recurring_feed = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:gap-daily",
                "SUMMARY:Early batch job",
                "DTSTART;TZID=America/New_York:20260308T023000",
                "DURATION:PT30M",
                "RRULE:FREQ=DAILY;COUNT=2",
                "END:VEVENT",
                "END:VCALENDAR",
            ]
        )
        gap_evs = calendar_ics.events(
            gap_recurring_feed,
            datetime(2026, 3, 8, 0, 0, tzinfo=ny),
            datetime(2026, 3, 12, 0, 0, tzinfo=ny),
            ny,
        )
        later = [
            e
            for e in gap_evs
            if e.start.date().isoformat() in ("2026-03-09", "2026-03-10")
        ]
        self.assertEqual(
            [e.start.isoformat() for e in later],
            ["2026-03-09T02:30:00-04:00", "2026-03-10T02:30:00-04:00"],
        )
        self.assertEqual(
            [e.end.isoformat() for e in later],
            ["2026-03-09T03:00:00-04:00", "2026-03-10T03:00:00-04:00"],
        )

        # 4) Narrow query overlapping the normalized spring-forward occurrence (03:00-03:15)
        # must still include it even though the raw 02:30 seed maps past 03:10 before normalization.
        gap_overlap_feed = "\r\n".join(
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "BEGIN:VEVENT",
                "UID:gap-overlap",
                "SUMMARY:Gap overlap check",
                "DTSTART;TZID=America/New_York:20260308T023000",
                "DTEND;TZID=America/New_York:20260308T031500",
                "RRULE:FREQ=DAILY;COUNT=2",
                "END:VEVENT",
                "END:VCALENDAR",
            ]
        )
        overlap_evs = calendar_ics.events(
            gap_overlap_feed,
            datetime(2026, 3, 8, 3, 0, tzinfo=ny),
            datetime(2026, 3, 8, 3, 10, tzinfo=ny),
            ny,
        )
        self.assertEqual(len(overlap_evs), 1)
        self.assertEqual(overlap_evs[0].start.isoformat(), "2026-03-08T03:00:00-04:00")
        self.assertEqual(overlap_evs[0].end.isoformat(), "2026-03-08T03:15:00-04:00")


if __name__ == "__main__":
    unittest.main()
