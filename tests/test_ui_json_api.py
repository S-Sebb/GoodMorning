"""Contract tests for Phase 1 structured JSON API parity (Issue #504)."""

import gzip
import hashlib
import io
import json
import secrets
import sys
import tempfile
import unittest
from datetime import UTC, datetime
from pathlib import Path
from unittest import mock
from urllib.error import HTTPError
from urllib.request import Request, urlopen

from PIL import Image
from support import (
    TEMP_ROOT,
    FakeChamber,
    GatewayFixture,
    complete_profile,
    offline_provider_reads,
    start_server,
)

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.briefings import briefing_document as native
from goodmorning.calendar.calendar_store import CalendarStore
from goodmorning.records import letters as letter_records
from goodmorning.records import memory as memories
from goodmorning.records.inbox_store import InboxStore
from goodmorning.records.inbox_store import initialize as init_inbox
from goodmorning.security import maintenance as deploy_pause
from goodmorning.security.briefing_accounts import COOKIE
from goodmorning.web import ui_json
from goodmorning.web.briefing_server import BrowserApp


def sample_frame(start="2026-10-10T06:00", past=2):
    return {
        "start": start,
        "past": past,
        "hours": [
            [11.2 + i * 0.5, 10 if i < 6 else 65 if i < 9 else 15, 32 + i]
            for i in range(18)
        ],
        "sun": [["sunrise", 1.25], ["sunset", 12.5]],
        "night": [[0.0, 1.25], [12.5, 18.0]],
        "snow": False,
        "links": {
            "forecast": "https://open-meteo.com/en/docs",
            "air": "https://aqicn.org/city/london/",
        },
        "as_of": {
            "forecast": ["07:00", False],
            "air": ["06:45", True],
        },
        "air_now": {"us": 38},
    }


def rich_v2_morning(date="2026-10-10"):
    return {
        "v": 2,
        "lang": "en",
        "greeting": "Rain after noon, two meetings",
        "opening": "Good morning, Sam.",
        "closing": "Have a steady day.",
        "sections": [
            [
                "celebration",
                [
                    [
                        "celebration",
                        [["birthday"], ["days", 100, "2026-07-02"]],
                        "Happy birthday, Sam!",
                        "Ada",
                    ]
                ],
            ],
            [
                "weather",
                [
                    [
                        "weather",
                        [
                            [
                                "temperature",
                                "19°C",
                                "Mild afternoon. Bring a light jacket.",
                            ],
                            ["precipitation", "65%", "Showers expected after lunch."],
                            ["warning", None, "Gusty winds near the coast."],
                            ["air", "38", "Good air quality."],
                        ],
                        sample_frame(f"{date}T06:00", past=2),
                    ]
                ],
            ],
            [
                "schedule",
                [
                    [
                        "events",
                        [
                            [
                                "a1b2c3d4e5f60718",
                                1,
                                date,
                                "09:00–12:00",
                                "Architecture Sync",
                                "Room 4B",
                                "Bring API notes",
                            ],
                            [
                                "b2c3d4e5f6071829",
                                1,
                                date,
                                "10:00–11:00",
                                "Design Review",
                                "Zoom",
                                "",
                            ],
                            [
                                "d4e5f60718293a4b",
                                1,
                                date,
                                "10:30–10:45",
                                "Quick Triage",
                                "Desk",
                                "",
                            ],
                            [
                                "c3d4e5f60718293a",
                                1,
                                date,
                                "All day",
                                "Team Summit",
                                "HQ",
                                "",
                            ],
                            [
                                "draft_0123456789abcdef",
                                1,
                                date,
                                "TBC",
                                "Dentist Follow-up",
                                "Clinic",
                                "Call to confirm",
                            ],
                        ],
                    ]
                ],
            ],
            [
                "tasks",
                [
                    [
                        "actions",
                        [
                            [
                                "task_0123456789abcdef",
                                2,
                                "oc_0123456789abcdef",
                                date,
                                "open",
                                "Ship JSON API",
                                "Project: GoodMorning · Due: 2026-10-12",
                            ],
                            [
                                "task_1123456789abcdef",
                                1,
                                "oc_1123456789abcdef",
                                "",
                                "partial",
                                "Tidy notes",
                                "Optional · Soft target: 2026-10-20",
                            ],
                        ],
                    ],
                    [
                        "errands",
                        [
                            [
                                "task_2123456789abcdef",
                                1,
                                "Train fare watch",
                                "Tickets dropped to £34.",
                                [["Rail", "https://example.org/rail"]],
                                "Checked £34.",
                            ],
                            [
                                "task_3123456789abcdef",
                                1,
                                "Quiet errand",
                                "",
                                [],
                                "Nothing to report.",
                            ],
                        ],
                    ],
                ],
            ],
            [
                "attention",
                [
                    [
                        "decisions",
                        [
                            [
                                "ib_0123456789abcdef",
                                3,
                                "Try Rust Rune UI",
                                "Saved idea · Could speed up rendering significantly",
                            ],
                            [
                                "0123456789abcdef",
                                1,
                                "Calendar change: Sync moved",
                                "Moved to 09:00",
                            ],
                        ],
                    ]
                ],
            ],
            [
                "news",
                [
                    [
                        "news",
                        "UK",
                        [
                            [
                                "Grid battery rollout expands",
                                "New storage sites go live across the UK.",
                                [["BBC", "https://example.org/bbc-grid"]],
                            ]
                        ],
                        "GB",
                    ],
                    [
                        "news",
                        "Technology",
                        [
                            [
                                "WASM component model reaches milestone",
                                "Smaller binaries and faster startup times.",
                                [["TechNews", "https://example.org/wasm"]],
                            ]
                        ],
                    ],
                ],
            ],
            [
                "stocks",
                [
                    [
                        "holdings",
                        [
                            [
                                "sh600519",
                                "Kweichow Moutai",
                                date,
                                10,
                                1600.0,
                                1580.0,
                                1500.0,
                                "CNY",
                                25.0,
                                0.0,
                                False,
                            ],
                            [
                                "usAAPL",
                                "Apple",
                                date,
                                5,
                                225.5,
                                220.0,
                                190.0,
                                "USD",
                                0.0,
                                0.0,
                                False,
                            ],
                        ],
                        {"USD": {"closed": date, "next": "2026-10-12"}},
                        [["sh000001", date, 3300.5, 3280.0]],
                    ]
                ],
            ],
            [
                "anime",
                [
                    [
                        "episodes",
                        [
                            [
                                "anilist:12345",
                                "Frieren",
                                "葬送的芙莉莲",
                                "12",
                                "A Real Hero",
                                "真正的勇者",
                                f"{date}T23:00",
                                "https://example.org/frieren.jpg",
                            ]
                        ],
                    ]
                ],
            ],
            [
                "games",
                [
                    [
                        "deals",
                        [
                            [
                                "steam:367520",
                                "Hollow Knight",
                                50,
                                "£6.49",
                                "£12.99",
                                "2026-10-15T18:00",
                                "https://example.org/hk.jpg",
                            ]
                        ],
                    ]
                ],
            ],
            [
                "letter",
                [["letter", "2026-10-05", [4, 2, 1]]],
            ],
        ],
    }


def rich_v2_evening(date="2026-10-10"):
    return {
        "v": 2,
        "lang": "en",
        "greeting": "Clear skies tomorrow",
        "opening": "Good evening, Sam.",
        "sections": [
            [
                "weather",
                [
                    [
                        "outlook",
                        9,
                        18,
                        "partly",
                        ["dry"],
                        "warmer",
                        None,
                        [["jacket"]],
                        sample_frame("2026-10-11T06:00", past=0),
                    ]
                ],
            ],
        ],
    }


class ContentNegotiationTests(unittest.TestCase):
    def test_prefers_json_and_wants_json(self):
        self.assertFalse(ui_json.prefers_json(""))
        self.assertFalse(ui_json.prefers_json("*/*"))
        self.assertFalse(
            ui_json.prefers_json(
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"
            )
        )
        self.assertFalse(ui_json.prefers_json("text/html, application/json;q=0.5"))
        self.assertFalse(ui_json.prefers_json("text/html, application/json"))
        self.assertFalse(ui_json.prefers_json("text/*;q=1, application/json;q=0.2"))
        self.assertFalse(ui_json.prefers_json("text/*;q=0.5, application/json;q=0.5"))
        self.assertFalse(ui_json.prefers_json("application/json;q=0"))
        self.assertFalse(ui_json.prefers_json("application/json;q=0, */*;q=0.8"))
        self.assertFalse(ui_json.prefers_json("*/*;q=0.8, application/json;q=0"))
        self.assertTrue(ui_json.prefers_json("application/json"))
        self.assertTrue(ui_json.prefers_json("application/json, text/html;q=0.8"))
        self.assertTrue(ui_json.prefers_json("text/*;q=0.4, application/json;q=0.8"))
        self.assertTrue(ui_json.prefers_json("text/html;q=0, */*;q=0.8"))
        self.assertTrue(ui_json.prefers_json("application/*"))
        self.assertTrue(ui_json.prefers_json("application/vnd.goodmorning+json"))
        self.assertTrue(ui_json.wants_json("format=json", {"Accept": "text/html"}))
        self.assertFalse(
            ui_json.wants_json("format=html", {"Accept": "application/json"})
        )
        with self.assertRaises(ValueError):
            ui_json.wants_json("format=xml", {})


class StandaloneUIJsonAPITests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        complete_profile(self.root)
        # Enrich profile with secretary_name, gender, birthday, holiday_countries, stocks
        profile = self.root / "profile.md"
        profile.write_text(
            profile.read_text(encoding="utf-8")
            + "secretary_name: Ada\nuser_name: Sam\nbirthday: 02-13\ngender: woman\n"
            + "holiday_countries: GB-ENG\nsecretary_tone: Warm and crisp\n"
            + "stock_holdings: sh600519:10:1500,usAAPL:5:190\nstock_report: true\n",
            encoding="utf-8",
        )
        (self.root / "daily").mkdir(exist_ok=True)
        self.now = datetime(2026, 10, 10, 12, 0, tzinfo=UTC)
        self.date = "2026-10-10"
        self.chamber = FakeChamber()
        self.app = BrowserApp(
            self.root, self.chamber, now=lambda: self.now, preflight=True
        )
        self.server = start_server(self.app)
        self.addCleanup(self.server.shutdown)
        self.addCleanup(self.server.server_close)
        self.origin = f"http://127.0.0.1:{self.server.server_port}"

    def request(self, path, body=None, headers=None):
        req_headers = {"Origin": self.origin}
        if body is not None:
            req_headers["Content-Type"] = "application/json"
            req_headers["X-Briefing-CSRF"] = self.app.csrf
        req_headers.update(headers or {})
        req = Request(
            self.origin + path,
            data=json.dumps(body).encode() if body is not None else None,
            headers=req_headers,
        )
        try:
            response = urlopen(req, timeout=5)
        except HTTPError as error:
            response = error
        with response:
            return response.status, dict(response.headers), response.read()

    def test_edition_and_offline_json_parity_preserves_legacy_defaults(self):
        gm_doc = rich_v2_morning(self.date)
        gn_doc = rich_v2_evening(self.date)
        (self.root / f"daily/{self.date}.gm.json").write_text(
            native.encode(gm_doc), encoding="utf-8"
        )
        (self.root / f"daily/{self.date}.gn.json").write_text(
            native.encode(gn_doc), encoding="utf-8"
        )
        # Seed a real cached responsive WebP preview image for the UK news story
        img_dir = self.root / "browser-images" / self.date
        img_dir.mkdir(parents=True, exist_ok=True)
        buf = io.BytesIO()
        Image.new("RGB", (600, 400), (40, 90, 140)).save(buf, format="WEBP")
        webp_bytes = buf.getvalue()
        digest = hashlib.sha256(webp_bytes).hexdigest()
        fname = digest + ".webp"
        (img_dir / fname).write_bytes(webp_bytes)
        (img_dir / "manifest.json").write_text(
            json.dumps(
                {
                    "https://example.org/bbc-grid": {
                        "status": "cached",
                        "file": fname,
                        "sha256": digest,
                        "alt": "Battery storage site in Kent",
                    }
                }
            ),
            encoding="utf-8",
        )

        # Legacy GET /api/edition/<date>/<kind> default stays minimal {job, regeneration_request}
        status, _, raw = self.request(f"/api/edition/{self.date}/gm")
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(raw), {"job": None, "regeneration_request": None})

        # ?format=json and Accept: application/json both return rich structured briefing JSON
        for path, hdrs in (
            (f"/api/edition/{self.date}/gm?format=json", {}),
            (f"/api/edition/{self.date}/gm", {"Accept": "application/json"}),
        ):
            status, headers, raw = self.request(path, headers=hdrs)
            self.assertEqual(status, 200)
            self.assertIn("Accept", headers.get("Vary", ""))
            data = json.loads(raw)
            self.assertEqual(data["schema_version"], 1)
            self.assertEqual(data["state"], "ready")
            self.assertFalse(data["missing"])
            self.assertEqual(data["greeting"], "Rain after noon, two meetings")
            self.assertEqual(data["opening"], "Good morning, Sam.")
            self.assertEqual(data["closing"], "Have a steady day.")
            self.assertEqual(len(data["week_days"]), 7)
            self.assertIsNotNone(data["prepared_time"])

            by_type = {s["type"]: s for s in data["sections"]}
            self.assertIn("weather", by_type)
            wx = by_type["weather"]["blocks"][0]
            self.assertEqual(wx["type"], "weather")
            self.assertTrue(wx["has_frame"])
            self.assertEqual(len(wx["hourly"]["points"]), 18)
            self.assertEqual(wx["hourly"]["units"]["temperature"], "°C")
            self.assertEqual(wx["hourly"]["units"]["aqi"], "US AQI")
            self.assertTrue(wx["hourly"]["as_of"]["air"]["stale"])
            self.assertEqual(wx["warning"], "Gusty winds near the coast.")

            news_blocks = by_type["news"]["blocks"]
            self.assertEqual([b["category"] for b in news_blocks], ["UK", "Technology"])
            self.assertEqual(news_blocks[0]["country_code"], "GB")
            self.assertEqual(
                news_blocks[0]["stories"][0]["sources"][0]["url"],
                "https://example.org/bbc-grid",
            )
            cached_img = news_blocks[0]["stories"][0]["image"]
            self.assertIsNotNone(cached_img)
            self.assertEqual(cached_img["src"], f"/media/{fname}")
            self.assertEqual(cached_img["small_src"], f"/media/thumb-v1/{fname}")
            self.assertEqual(cached_img["small_width"], 320)
            self.assertEqual(cached_img["width"], 600)
            self.assertEqual(cached_img["height"], 400)
            self.assertEqual(cached_img["alt"], "Battery storage site in Kent")
            self.assertNotIn("thumb", cached_img)

            sched = by_type["schedule"]["blocks"][0]
            self.assertEqual(sched["rain_marker"]["date"], self.date)
            events = sched["days"][0]["events"]
            tbc = next(e for e in events if e["title"] == "Dentist Follow-up")
            self.assertTrue(tbc["unknown_time"])
            all_day = next(e for e in events if e["title"] == "Team Summit")
            self.assertTrue(all_day["all_day"])
            self.assertFalse(all_day["unknown_time"])
            sync = next(e for e in events if e["title"] == "Architecture Sync")
            design = next(e for e in events if e["title"] == "Design Review")
            triage = next(e for e in events if e["title"] == "Quick Triage")
            # 3-way overlapping intervals must all record each other
            self.assertEqual(set(sync["overlaps"]), {"Design Review", "Quick Triage"})
            self.assertEqual(
                set(design["overlaps"]), {"Architecture Sync", "Quick Triage"}
            )
            self.assertEqual(
                set(triage["overlaps"]), {"Architecture Sync", "Design Review"}
            )

            tasks_blocks = by_type["tasks"]["blocks"]
            actions = tasks_blocks[0]
            self.assertEqual(actions["type"], "actions")
            today_proj = actions["days"][0]["projects"][0]
            self.assertEqual(today_proj["project"], "GoodMorning")
            self.assertEqual(today_proj["items"][0]["due_date"], "2026-10-12")
            self.assertFalse(today_proj["items"][0]["due_soft"])
            undated_item = actions["days"][1]["projects"][0]["items"][0]
            self.assertTrue(undated_item["optional"])
            self.assertTrue(undated_item["flexible"])
            self.assertTrue(undated_item["due_soft"])

            errands = tasks_blocks[1]
            self.assertEqual(len(errands["items"]), 1)
            self.assertEqual(errands["items"][0]["title"], "Train fare watch")

            decisions = by_type["attention"]["blocks"][0]["items"]
            self.assertEqual(decisions[0]["idea_entry_id"], "ib_0123456789abcdef")
            self.assertTrue(decisions[0]["reviewable"])
            self.assertFalse(decisions[1]["reviewable"])

            stocks = by_type["stocks"]["blocks"][0]
            self.assertEqual([m["currency"] for m in stocks["markets"]], ["CNY", "USD"])
            self.assertEqual(stocks["markets"][0]["indices"][0]["code"], "sh000001")
            self.assertTrue(stocks["markets"][1]["closed"]["closed_today"])

            self.assertEqual(by_type["anime"]["blocks"][0]["items"][0]["episode"], "12")
            self.assertEqual(
                by_type["games"]["blocks"][0]["items"][0]["discount_percent"], 50
            )
            self.assertEqual(by_type["celebration"]["blocks"][0]["signer"], "Ada")
            self.assertEqual(
                by_type["letter"]["blocks"][0]["counts"],
                {"finished": 4, "habits": 2, "ideas": 1},
            )

        # Evening outlook with hourly series
        status, _, raw = self.request(f"/api/edition/{self.date}/gn?format=json")
        self.assertEqual(status, 200)
        gn_data = json.loads(raw)
        outlook = gn_data["sections"][0]["blocks"][0]
        self.assertEqual(outlook["type"], "outlook")
        self.assertEqual((outlook["low_c"], outlook["high_c"]), (9, 18))
        self.assertEqual(len(outlook["hourly"]["points"]), 18)

        # Offline HTML default remains untouched, including when wildcard text/* outranks JSON
        for hdrs in ({}, {"Accept": "text/*;q=1, application/json;q=0.2"}):
            status, headers, body = self.request("/offline/gm", headers=hdrs)
            self.assertEqual(status, 200)
            self.assertTrue(headers["Content-Type"].startswith("text/html"))
            self.assertIn(b"Rain after noon", body)

        # Offline JSON via /offline/gm?format=json, Accept: application/json, and /api/offline/gm
        for path, hdrs in (
            ("/offline/gm?format=json", {}),
            ("/offline/gm", {"Accept": "application/json"}),
            ("/api/offline/gm", {}),
        ):
            status, headers, raw = self.request(
                path, headers={**hdrs, "Accept-Encoding": "identity"}
            )
            self.assertEqual(status, 200)
            self.assertTrue(headers["Content-Type"].startswith("application/json"))
            self.assertIsNone(headers.get("Content-Encoding"))
            self.assertEqual(headers["Cache-Control"], "no-store")
            self.assertTrue(headers.get("X-GoodMorning-Owner"))
            etag_id = headers["ETag"]
            self.assertNotIn(self.app.csrf.encode(), raw)
            payload = json.loads(raw)
            self.assertTrue(payload["offline"])
            self.assertEqual(payload["kind"], "gm")
            self.assertEqual(payload["date"], self.date)
            self.assertEqual(len(payload["sections"]), 10)
            # Conditional 304 support for identity representation
            s304, h304, b304 = self.request(
                path,
                headers={
                    **hdrs,
                    "Accept-Encoding": "identity",
                    "If-None-Match": etag_id,
                },
            )
            self.assertEqual((s304, b304), (304, b""))
            self.assertEqual(
                h304["X-GoodMorning-Owner"], headers["X-GoodMorning-Owner"]
            )
            # Gzip representation gets a distinct encoding-specific ETag
            sgz, hgz, bgz = self.request(
                path, headers={**hdrs, "Accept-Encoding": "gzip"}
            )
            self.assertEqual(sgz, 200)
            self.assertEqual(hgz.get("Content-Encoding"), "gzip")
            etag_gz = hgz["ETag"]
            self.assertNotEqual(etag_gz, etag_id)
            self.assertEqual(json.loads(gzip.decompress(bgz))["date"], self.date)
            # Same-encoding conditional -> 304; cross-encoding conditional -> 200
            self.assertEqual(
                self.request(
                    path,
                    headers={
                        **hdrs,
                        "Accept-Encoding": "gzip",
                        "If-None-Match": etag_gz,
                    },
                )[0],
                304,
            )
            self.assertEqual(
                self.request(
                    path,
                    headers={
                        **hdrs,
                        "Accept-Encoding": "identity",
                        "If-None-Match": etag_gz,
                    },
                )[0],
                200,
            )

    def test_preview_json_and_evening_checkin_json_flow(self):
        # Set up a v2 task so evening preflight opens a real check-in form
        init_inbox(self.root)
        inbox = InboxStore(self.root, write=True)
        try:
            inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Finish Phase 1 API",
                    "task": {
                        "title": "Finish Phase 1 API",
                        "project": "GoodMorning",
                        "planned_date": self.date,
                        "timezone": "Europe/London",
                    },
                },
                "ses_setup",
                "k1",
                f"{self.date}T08:00:00+01:00",
            )
        finally:
            inbox.close()

        # Start evening briefing job (preflight initializes check-in)
        offline_provider_reads(self)
        status, _, raw = self.request(
            "/api/generate", {"date": self.date, "kind": "gn"}
        )
        self.assertEqual(status, 202)
        job_id = json.loads(raw)["job"]
        # Wait for preflight thread to reach waiting state
        for _ in range(100):
            st = self.app.status(job_id)
            if st["state"] == "waiting":
                break
            import time

            time.sleep(0.02)

        # Structured preview JSON before any section is written still returns job + check-in state
        status, _, raw = self.request(f"/api/jobs/{job_id}/preview?format=json")
        self.assertEqual(status, 200)
        preview = json.loads(raw)
        self.assertIsNone(preview["revision"])
        self.assertEqual(preview["job"]["state"], "waiting")
        self.assertIsNotNone(preview["checkin"])
        self.assertTrue(preview["checkin"]["active"])
        form_id = preview["checkin"]["form_id"]
        self.assertTrue(
            any(f["key"] == "completed" for f in preview["checkin"]["fields"])
        )
        self.assertEqual(preview["checkin"]["already_done"], [])
        from goodmorning.web.ui_json import extract_checkin

        extracted = extract_checkin(
            job_id,
            {
                "forms": [
                    {
                        "id": form_id,
                        "checkin": True,
                        "title": "Evening check-in",
                        "fields": [],
                        "already_done": ["Morning run", "Water plants"],
                    }
                ]
            },
        )
        self.assertEqual(extracted["already_done"], ["Morning run", "Water plants"])

        # Write a synthetic preview checkpoint and test both legacy HTML & new JSON preview modes
        checkpoint = {
            "plan": [["weather", "Weather"], ["tasks", "Tasks"]],
            "outcomes": ["ready", "skipped"],
            "document": rich_v2_evening(self.date),
        }
        (self.app.job_dir / f"{job_id}.preview.json").write_text(
            json.dumps(checkpoint), encoding="utf-8"
        )

        # Legacy preview keeps HTML fragments
        status, _, raw = self.request(f"/api/jobs/{job_id}/preview?after=-1")
        self.assertEqual(status, 200)
        legacy = json.loads(raw)
        self.assertIn("html", legacy["changes"][0])
        self.assertIn("sections", legacy)
        self.assertIsInstance(legacy["sections"], str)

        # Structured JSON preview returns zero HTML and full structured blocks + incremental after=
        status, _, raw = self.request(
            f"/api/jobs/{job_id}/preview?after=-1",
            headers={"Accept": "application/json"},
        )
        self.assertEqual(status, 200)
        structured = json.loads(raw)
        self.assertEqual(structured["resolved"], 2)
        self.assertEqual(structured["planned"], 2)
        self.assertEqual(len(structured["sections"]), 1)
        self.assertNotIn("html", structured["changes"][0])
        self.assertEqual(structured["changes"][0]["section"]["type"], "weather")
        self.assertEqual(structured["changes"][1], {"index": 1, "state": "skipped"})
        self.assertEqual(structured["plan"][0]["state"], "ready")
        self.assertEqual(structured["plan"][1]["state"], "skipped")

        # Incremental after=1 omits full `sections` and only returns index 1 in changes
        status, _, raw = self.request(f"/api/jobs/{job_id}/preview?after=1&format=json")
        self.assertEqual(status, 200)
        inc = json.loads(raw)
        self.assertNotIn("sections", inc)
        self.assertEqual([c["index"] for c in inc["changes"]], [1])

        # Incremental after=2 (nothing changed) omits `sections` and returns empty changes
        status, _, raw = self.request(f"/api/jobs/{job_id}/preview?after=2&format=json")
        self.assertEqual(status, 200)
        inc_empty = json.loads(raw)
        self.assertNotIn("sections", inc_empty)
        self.assertEqual(inc_empty["changes"], [])

        # Answer evening check-in purely via JSON POST
        status, _, raw = self.request(
            f"/api/jobs/{job_id}/form/{form_id}/reply",
            {"answer": {"completed": ["none"], "details": "No other updates"}},
        )
        self.assertEqual(status, 200)
        self.assertTrue(json.loads(raw)["answered"])

    def test_schedule_json_parity_and_optimistic_tick(self):
        # Populate calendar + task store
        cal = CalendarStore(str(self.root / "calendar.sqlite"))
        try:
            cal.add(
                {
                    "subject": "Standup",
                    "start": f"{self.date}T09:00:00+01:00",
                    "end": f"{self.date}T09:30:00+01:00",
                    "location": "Main Desk",
                    "notes": "Quick sync",
                }
            )
            cal.add(
                {
                    "subject": "Overlap Call",
                    "start": f"{self.date}T09:15:00+01:00",
                    "end": f"{self.date}T10:00:00+01:00",
                }
            )
        finally:
            cal.close()

        init_inbox(self.root)
        inbox = InboxStore(self.root, write=True)
        try:
            # Add tasks in scrambled order to verify Day-view checklist_order sorting
            inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Submit report",
                    "task": {
                        "title": "Submit report",
                        "project": "Work",
                        "planned_date": self.date,
                        "due_date": "2026-10-12",
                        "optional": True,
                        "timezone": "Europe/London",
                    },
                },
                "ses_setup",
                "k_todo",
                f"{self.date}T07:00:00+01:00",
            )
            inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Afternoon call",
                    "task": {
                        "title": "Afternoon call",
                        "planned_date": self.date,
                        "time_of_day": "afternoon",
                        "timezone": "Europe/London",
                    },
                },
                "ses_setup",
                "k_aft",
                f"{self.date}T07:00:00+01:00",
            )
            inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Morning email",
                    "task": {
                        "title": "Morning email",
                        "planned_date": self.date,
                        "time_of_day": "morning",
                        "timezone": "Europe/London",
                    },
                },
                "ses_setup",
                "k_morn_todo",
                f"{self.date}T07:00:00+01:00",
            )
            inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Stretch",
                    "task": {
                        "title": "Stretch",
                        "repeat": {"interval_days": 1, "start": "2026-10-01"},
                        "time_of_day": "morning",
                        "timezone": "Europe/London",
                    },
                },
                "ses_setup",
                "k_hab",
                f"{self.date}T07:00:00+01:00",
            )
            inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Take vitamins",
                    "task": {
                        "title": "Take vitamins",
                        "repeat": {"interval_days": 1, "start": "2026-10-01"},
                        "when": {"morning_before": "08:00"},
                        "timezone": "Europe/London",
                    },
                },
                "ses_setup",
                "k_trigger",
                f"{self.date}T07:00:00+01:00",
            )
        finally:
            inbox.close()

        # Morning briefing started at 07:30 local triggers the morning_before 08:00 reminder
        jobs_dir = self.root / "browser-jobs"
        jobs_dir.mkdir(exist_ok=True)
        (jobs_dir / "jobs.json").write_text(
            json.dumps(
                {
                    f"{self.date}.gm": {
                        "generation_started_at": datetime.fromisoformat(
                            f"{self.date}T07:30:00+01:00"
                        ).timestamp()
                    }
                }
            ),
            encoding="utf-8",
        )

        # Legacy default still returns HTML `view`
        status, _, raw = self.request("/api/schedule?week=0")
        self.assertEqual(status, 200)
        legacy = json.loads(raw)
        self.assertIn('<div class="schedule-toolbar"', legacy["view"])

        # Structured Week JSON via ?format=json
        status, _, raw = self.request("/api/schedule?week=0&format=json")
        self.assertEqual(status, 200)
        week = json.loads(raw)
        self.assertNotIn("view", week)
        self.assertTrue(week["ready"])
        self.assertEqual(week["mode"], "week")
        self.assertEqual(len(week["days"]), 7)
        self.assertEqual(week["start"], week["days"][0]["date"])
        self.assertEqual(week["end"], week["days"][-1]["date"])
        today_entry = next(d for d in week["days"] if d["is_today"])
        self.assertEqual(today_entry["date"], self.date)
        standup = next(e for e in today_entry["events"] if e["title"] == "Standup")
        self.assertEqual(standup["place"], "Main Desk")
        self.assertIn("Overlap Call", standup["overlaps"])
        self.assertEqual(standup["starts_at"], f"{self.date}T09:00:00+01:00")
        self.assertEqual(standup["ends_at"], f"{self.date}T09:30:00+01:00")

        habit = next(t for t in today_entry["tasks"] if t["title"] == "Stretch")
        self.assertTrue(habit["tickable"])
        self.assertEqual(habit["kind"], "routine")
        self.assertEqual(habit["time_of_day"], "morning")
        self.assertTrue(habit["cadence"])
        todo = next(t for t in today_entry["tasks"] if t["title"] == "Submit report")
        self.assertTrue(todo["optional"])
        self.assertEqual(todo["project"], "Work")
        self.assertEqual(todo["due_date"], "2026-10-12")
        vitamins = next(
            t for t in today_entry["tasks"] if t["title"] == "Take vitamins"
        )
        self.assertEqual(vitamins["when"], {"morning_before": "08:00"})
        self.assertEqual(vitamins["timezone"], "Europe/London")
        self.assertIn("08:00", vitamins["trigger_label"])
        self.assertIn("Europe/London", vitamins["trigger_label"])

        # Structured Day JSON via Accept: application/json
        status, _, raw = self.request(
            "/api/schedule?view=day&day=0", headers={"Accept": "application/json"}
        )
        self.assertEqual(status, 200)
        day_data = json.loads(raw)
        self.assertEqual(day_data["mode"], "day")
        self.assertEqual(len(day_data["days"]), 1)
        self.assertEqual(day_data["start"], self.date)
        self.assertEqual(day_data["end"], self.date)
        # Day-view tasks follow canonical checklist_order: timed (routines before todos), then untimed (routines before todos)
        self.assertEqual(
            [t["title"] for t in day_data["days"][0]["tasks"]],
            [
                "Stretch",
                "Morning email",
                "Afternoon call",
                "Take vitamins",
                "Submit report",
            ],
        )

        # DST fall-back day (2026-10-25 in Europe/London): 01:40 BST (+01:00) must sort before 01:10 GMT (+00:00)
        dst_day = "2026-10-25"
        cal = CalendarStore(str(self.root / "calendar.sqlite"))
        try:
            cal.add(
                {
                    "subject": "Post-fallback GMT",
                    "start": f"{dst_day}T01:10:00+00:00",
                    "end": f"{dst_day}T01:30:00+00:00",
                }
            )
            cal.add(
                {
                    "subject": "Pre-fallback BST",
                    "start": f"{dst_day}T01:40:00+01:00",
                    "end": f"{dst_day}T01:55:00+01:00",
                }
            )
        finally:
            cal.close()
        status, _, raw = self.request("/api/schedule?view=day&day=15&format=json")
        self.assertEqual(status, 200)
        dst_data = json.loads(raw)
        self.assertEqual(dst_data["start"], dst_day)
        self.assertEqual(dst_data["end"], dst_day)
        dst_events = dst_data["days"][0]["events"]
        self.assertEqual(
            [e["title"] for e in dst_events],
            ["Pre-fallback BST", "Post-fallback GMT"],
        )
        self.assertEqual(dst_events[0]["starts_at"], f"{dst_day}T01:40:00+01:00")
        self.assertEqual(dst_events[0]["ends_at"], f"{dst_day}T01:55:00+01:00")
        self.assertEqual(dst_events[1]["starts_at"], f"{dst_day}T01:10:00+00:00")
        self.assertEqual(dst_events[1]["ends_at"], f"{dst_day}T01:30:00+00:00")

        # Optimistic tick using task_id + revision from JSON, then stale revision -> 409
        tick_body = {
            "id": habit["task_id"],
            "date": self.date,
            "revision": habit["revision"],
            "done": True,
            "key": secrets.token_hex(16),
        }
        status, _, raw = self.request("/api/schedule/tick", tick_body)
        self.assertEqual(status, 200)
        self.assertTrue(json.loads(raw)["saved"])
        stale_body = {**tick_body, "done": False, "key": secrets.token_hex(16)}
        status, _, _ = self.request("/api/schedule/tick", stale_body)
        self.assertEqual(status, 409)

        # Invalid format rejected
        self.assertEqual(self.request("/api/schedule?format=xml")[0], 404)

    def test_letters_about_me_and_bootstrap_json(self):
        # Letters empty state
        status, _, raw = self.request("/api/letters")
        self.assertEqual(status, 200)
        empty = json.loads(raw)
        self.assertEqual(empty["weeks"], [])
        self.assertIsNone(empty["letter"])
        self.assertTrue(empty["enabled"])

        # Save a weekly letter and read via /api/letters and /api/letters/<week>
        letter_records.write(
            self.root,
            {
                "v": 1,
                "week": "2026-10-05",
                "lang": "en",
                "opening": "Great week of progress.",
                "signoff": "Rest well!",
                "finished": [["GoodMorning", [["API parity", 1]]]],
                "habits": [["Stretch", 5, 3]],
                "ideas": ["Rune client"],
                "next": {
                    "complete": True,
                    "planned": 2,
                    "events": [["2026-10-12", "10:00", "Demo"]],
                    "deadlines": [["2026-10-14", "Release"]],
                },
            },
        )
        status, _, raw = self.request("/api/letters")
        self.assertEqual(status, 200)
        data = json.loads(raw)
        self.assertEqual(data["latest_week"], "2026-10-05")
        self.assertEqual(len(data["weeks"]), 1)
        self.assertEqual(data["letter"]["opening"], "Great week of progress.")
        self.assertEqual(data["letter"]["habits"][0]["streak_weeks"], 3)
        self.assertEqual(len(data["letter"]["next"]["items"]), 2)

        status, _, raw = self.request("/api/letters/2026-10-05")
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(raw)["letter"]["week"], "2026-10-05")
        self.assertEqual(self.request("/api/letters/2026-09-28")[0], 404)

        # About Me GET + POST round-trip
        memories.change(
            self.root,
            0,
            note={"life": "Lives in London", "projects": {"GoodMorning": "Phase 1"}},
        )
        status, _, raw = self.request("/api/about-me")
        self.assertEqual(status, 200)
        about = json.loads(raw)
        self.assertTrue(about["ready"])
        self.assertEqual(about["profile"]["birthday"]["value"], "02-13")
        self.assertEqual(about["profile"]["gender"]["person_icon"], "woman")
        self.assertEqual(about["calendar"]["holiday_countries"]["codes"], ["GB-ENG"])
        self.assertTrue(len(about["calendar"]["holiday_regions"]) > 0)
        self.assertTrue(about["extras"]["stock_report"]["configured"])
        self.assertEqual(len(about["extras"]["stock_report"]["holdings"]), 2)
        self.assertEqual(about["memory"]["projects"][0]["name"], "GoodMorning")
        self.assertTrue(any(f["field"] == "user_name" for f in about["fields"]))

        # Edit a field using contract returned by GET /api/about-me
        status, _, raw = self.request(
            "/api/about-me",
            {
                "field": "memory:life",
                "value": "Lives in London, enjoys tea",
                "revision": about["memory"]["revision"],
            },
        )
        self.assertEqual(status, 200)
        updated = json.loads(self.request("/api/about-me")[2])
        self.assertEqual(updated["memory"]["revision"], about["memory"]["revision"] + 1)
        life = next(p for p in updated["memory"]["parts"] if p["key"] == "life")
        self.assertEqual(life["value"], "Lives in London, enjoys tea")

        # Unified UI Bootstrap (all pages + invalid page) must make zero live app.status() engine calls
        active_job_id = secrets.token_hex(16)
        self.app.jobs[f"{self.date}.gm"] = {
            "id": active_job_id,
            "date": self.date,
            "kind": "gm",
            "state": "running",
        }
        with mock.patch.object(
            self.app,
            "status",
            side_effect=AssertionError("bootstrap must not call app.status"),
        ) as status_spy:
            for page_name in (
                None,
                "gm",
                "gn",
                "schedule",
                "chat",
                "letters",
                "about-me",
                "initialize",
            ):
                qs = f"?page={page_name}" if page_name else ""
                status, headers, raw = self.request("/api/ui/bootstrap" + qs)
                self.assertEqual(status, 200, page_name)
                self.assertTrue(headers.get("X-GoodMorning-Owner"))
                boot = json.loads(raw)
                self.assertEqual(boot["schema_version"], 1)
                self.assertEqual(boot["csrf"], self.app.csrf)
                self.assertEqual(boot["language"], "en")
                self.assertIn("style", boot["appearance"])
                self.assertIn("options", boot["appearance"])
                self.assertEqual(boot["secretary"]["name"], "Ada")
                self.assertEqual(boot["secretary"]["tone"], "Warm and crisp")
                self.assertEqual(boot["owner"]["account_mode"], "local")
                self.assertFalse(boot["gateway"]["hosted"])
                self.assertIn("version", boot["release"])
                self.assertIn("gm", boot["briefings"]["editions"])
                self.assertIn("gn", boot["briefings"]["editions"])
                self.assertEqual(
                    boot["briefings"]["editions"]["gm"]["job"], active_job_id
                )
                self.assertEqual(
                    boot["briefings"]["editions"]["gm"]["job_state"], "running"
                )
                self.assertEqual(
                    boot["briefings"]["editions"]["gm"]["state"], "running"
                )
            self.assertEqual(status_spy.call_count, 0)
        self.app.jobs.pop(f"{self.date}.gm", None)
        self.assertEqual(self.request("/api/ui/bootstrap?page=nope")[0], 400)

        # Standalone /api/activity parity
        status, _, raw = self.request("/api/activity")
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(raw), {"activity": []})

        # Existing HTML pages stay untouched
        for html_path in ("/about-me", "/letters", "/schedule"):
            status, headers, _ = self.request(html_path)
            self.assertEqual(status, 200, html_path)
            self.assertTrue(headers["Content-Type"].startswith("text/html"))

    def test_v1_blocks_zh_cn_and_uninitialized_profile(self):
        v1_doc = {
            "v": 1,
            "lang": "zh-CN",
            "greeting": "今天有阵雨",
            "opening": "早上好，Sam。",
            "sections": [
                [
                    "weather",
                    [
                        [
                            "weather",
                            [
                                ["temperature", "14°C", "偏凉。"],
                                ["precipitation", "0%", "无雨。"],
                                ["air", "31", "空气良。"],
                            ],
                        ]
                    ],
                ],
                [
                    "schedule",
                    [
                        [
                            "agenda",
                            [[self.date, "09:00", "组会", "A教室", "带笔记"]],
                        ],
                        [
                            "flexible",
                            [[self.date, "open", "整理资料", "Project: 研究"]],
                        ],
                    ],
                ],
                [
                    "must-do",
                    [
                        [
                            "tasks",
                            [
                                ["open", "提交报告", "Due: 2026-10-12"],
                                ["open", "整理书桌", "弹性"],
                            ],
                        ]
                    ],
                ],
                [
                    "notes",
                    [
                        ["p", "简短说明。", [["示例", "https://example.org"]]],
                        ["list", ["第一条", "第二条"]],
                        ["table", ["列1", "列2"], [["值1", "值2"]]],
                    ],
                ],
            ],
        }
        (self.root / f"daily/{self.date}.gm.json").write_text(
            native.encode(v1_doc), encoding="utf-8"
        )
        # Switch website language to zh-CN
        status, _, _ = self.request("/api/language", {"language": "zh-CN"})
        self.assertEqual(status, 200)
        status, _, raw = self.request(f"/api/edition/{self.date}/gm?format=json")
        self.assertEqual(status, 200)
        ed = json.loads(raw)
        by_type = {s["type"]: s for s in ed["sections"]}
        self.assertFalse(by_type["weather"]["blocks"][0]["has_frame"])
        self.assertEqual(by_type["schedule"]["blocks"][0]["type"], "agenda")
        self.assertEqual(by_type["schedule"]["blocks"][1]["type"], "flexible")
        must_do_tasks = by_type["must-do"]["blocks"][0]
        self.assertEqual(must_do_tasks["type"], "tasks")
        # tasks blocks must not mark non-flexible must-do tasks as flexible just because they lack a row date
        self.assertFalse(must_do_tasks["items"][0]["flexible"])
        self.assertEqual(must_do_tasks["items"][0]["due_date"], "2026-10-12")
        self.assertTrue(must_do_tasks["items"][1]["flexible"])
        self.assertEqual(
            [b["type"] for b in by_type["notes"]["blocks"]], ["p", "list", "table"]
        )

        # Uninitialized profile stays safe on bootstrap, schedule JSON, about-me, and letters
        (self.root / "profile.md").unlink()
        self.app.profile_cache = None
        boot = json.loads(self.request("/api/ui/bootstrap?page=initialize")[2])
        self.assertFalse(boot["initialized"])
        self.assertEqual(boot["default_mode"], "initialize")
        self.assertEqual(boot["language"], "zh-CN")
        sched = json.loads(self.request("/api/schedule?format=json")[2])
        self.assertFalse(sched["ready"])
        about = json.loads(self.request("/api/about-me")[2])
        self.assertFalse(about["ready"])
        self.assertTrue(about["readonly"])
        letters_data = json.loads(self.request("/api/letters")[2])
        self.assertEqual(letters_data["weeks"], [])


class GatewayUIJsonAPITests(GatewayFixture):
    def _make_backend(self, greeting):
        runtime_dir = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(runtime_dir.cleanup)
        runtime = Path(runtime_dir.name)
        complete_profile(runtime)
        (runtime / "daily").mkdir()
        doc = rich_v2_morning(self.date)
        doc["greeting"] = greeting
        (runtime / f"daily/{self.date}.gm.json").write_text(
            native.encode(doc), encoding="utf-8"
        )
        backend_app = BrowserApp(
            runtime,
            FakeChamber(),
            now=lambda: datetime(2026, 10, 10, 12, 0, tzinfo=UTC),
            preflight=True,
        )
        backend_key = secrets.token_urlsafe(32)
        server = start_server(
            backend_app,
            gateway_key=backend_key,
            public_origins=(
                "https://gm.example.test",
                "https://gn.example.test",
                "https://sec.example.test",
            ),
        )
        self.addCleanup(server.shutdown)
        self.addCleanup(server.server_close)
        return backend_app, server, backend_key

    def setUp(self):
        super().setUp()
        self.date = "2026-10-10"
        # Distinct isolated backends for Alice and Bob with distinct private greetings
        self.backend_app, self.real_backend, alice_key = self._make_backend(
            "Rain after noon, two meetings"
        )
        self.bob_app, self.bob_backend, bob_key = self._make_backend(
            "Bob private morning briefing"
        )
        registry = json.loads((self.root / "backends.json").read_text())
        registry[self.id] = {
            "port": self.real_backend.server_port,
            "key": alice_key,
        }
        registry[self.other] = {
            "port": self.bob_backend.server_port,
            "key": bob_key,
        }
        (self.root / "backends.json").write_text(json.dumps(registry))

    def test_auth_enforcement_and_gateway_enrichment(self):
        # Unauthenticated requests are rejected with 401 JSON (and no owner header)
        for path, hdrs in (
            ("/api/ui/bootstrap", {}),
            ("/api/about-me", {}),
            ("/api/letters", {}),
            ("/api/offline/gm", {}),
            ("/offline/gm?format=json", {}),
            ("/offline/gm", {"Accept": "application/json"}),
            (f"/api/edition/{self.date}/gm?format=json", {}),
            ("/api/schedule?format=json", {}),
        ):
            status, headers, _ = self.request(path, headers=hdrs)
            self.assertEqual(status, 401, path)
            self.assertNotIn("X-GoodMorning-Owner", headers)

        # Unauthenticated HTML /offline/gm still redirects to /login
        status, headers, _ = self.request("/offline/gm")
        self.assertEqual((status, headers["Location"]), (302, "/login"))

        # Sign in Alice permanently
        self.permanent()

        # Bootstrap enriched by gateway with session CSRF, owner tag, hosts, push key
        status, headers, raw = self.request("/api/ui/bootstrap?page=gm")
        self.assertEqual(status, 200)
        owner_alice = headers["X-GoodMorning-Owner"]
        self.assertTrue(owner_alice)
        boot = json.loads(raw)
        self.assertEqual(boot["csrf"], self.csrf)
        self.assertNotEqual(boot["csrf"], self.backend_app.csrf)
        self.assertEqual(boot["owner"]["owner_tag"], owner_alice)
        self.assertEqual(boot["owner"]["username"], "alice")
        self.assertEqual(boot["owner"]["account_mode"], "hosted")
        self.assertTrue(boot["gateway"]["hosted"])
        self.assertIn("https://gm.example.test", boot["gateway"]["hosts"])
        self.assertTrue(boot["gateway"]["push"]["enabled"])
        self.assertTrue(boot["gateway"]["push"]["public_key"])

        # New secondary JSON routes forwarded cleanly
        self.assertEqual(self.request("/api/about-me")[0], 200)
        self.assertEqual(self.request("/api/letters")[0], 200)

        # Accept: application/json forwarded cleanly on /api/schedule and /api/edition
        status, _, raw = self.request(
            "/api/schedule?week=0", headers={"Accept": "application/json"}
        )
        self.assertEqual(status, 200)
        sched = json.loads(raw)
        self.assertNotIn("view", sched)
        self.assertEqual(len(sched["days"]), 7)

        status, _, raw = self.request(
            f"/api/edition/{self.date}/gm", headers={"Accept": "application/json"}
        )
        self.assertEqual(status, 200)
        ed = json.loads(raw)
        self.assertEqual(ed["state"], "ready")
        self.assertEqual(ed["greeting"], "Rain after noon, two meetings")

        # Offline JSON behind gateway: encoding-aware owner-scoped ETag, 304, no CSRF leaked
        alice_offline_etag = None
        for path, hdrs in (
            ("/api/offline/gm", {}),
            ("/offline/gm?format=json", {}),
            ("/offline/gm", {"Accept": "application/json"}),
        ):
            status, headers, raw = self.request(
                path, headers={**hdrs, "Accept-Encoding": "identity"}
            )
            self.assertEqual(status, 200, path)
            self.assertIsNone(headers.get("Content-Encoding"))
            self.assertEqual(headers["X-GoodMorning-Owner"], owner_alice)
            self.assertEqual(headers["Cache-Control"], "no-store")
            self.assertNotIn(self.csrf.encode(), raw)
            self.assertNotIn(self.backend_app.csrf.encode(), raw)
            payload = json.loads(raw)
            self.assertTrue(payload["offline"])
            self.assertEqual(payload["greeting"], "Rain after noon, two meetings")
            self.assertEqual(len(payload["sections"]), 10)
            etag_id = headers["ETag"]
            alice_offline_etag = alice_offline_etag or etag_id
            s304, h304, b304 = self.request(
                path,
                headers={
                    **hdrs,
                    "Accept-Encoding": "identity",
                    "If-None-Match": etag_id,
                },
            )
            self.assertEqual(
                (s304, b304, h304["X-GoodMorning-Owner"]), (304, b"", owner_alice)
            )
            # Gzip representation gets a distinct ETag; cross-encoding If-None-Match returns 200
            sgz, hgz, bgz = self.request(
                path, headers={**hdrs, "Accept-Encoding": "gzip"}
            )
            self.assertEqual(sgz, 200)
            self.assertEqual(hgz.get("Content-Encoding"), "gzip")
            etag_gz = hgz["ETag"]
            self.assertNotEqual(etag_gz, etag_id)
            self.assertEqual(
                json.loads(gzip.decompress(bgz))["greeting"],
                "Rain after noon, two meetings",
            )
            self.assertEqual(
                self.request(
                    path,
                    headers={
                        **hdrs,
                        "Accept-Encoding": "gzip",
                        "If-None-Match": etag_gz,
                    },
                )[0],
                304,
            )
            self.assertEqual(
                self.request(
                    path,
                    headers={
                        **hdrs,
                        "Accept-Encoding": "identity",
                        "If-None-Match": etag_gz,
                    },
                )[0],
                200,
            )

        # Gateway maintenance pause returns JSON for negotiated offline JSON and HTML for offline HTML
        deploy_pause.set_state(self.store, True, reason="deploy test", by="test")
        try:
            for path, hdrs in (
                ("/api/offline/gm", {}),
                ("/offline/gm?format=json", {}),
                ("/offline/gm", {"Accept": "application/json"}),
            ):
                st, hdr, body = self.request(path, headers=hdrs)
                self.assertEqual(st, 503, path)
                self.assertTrue(
                    hdr["Content-Type"].startswith("application/json"), path
                )
                self.assertEqual(json.loads(body), deploy_pause.json_error())
            for hdrs in ({}, {"Accept": "text/*;q=1, application/json;q=0.2"}):
                st, hdr, body = self.request("/offline/gm", headers=hdrs)
                self.assertEqual(st, 503)
                self.assertTrue(hdr["Content-Type"].startswith("text/html"))
        finally:
            deploy_pause.set_state(self.store, False)

        # MaintenancePaused raised mid-request also returns JSON for negotiated offline JSON
        with mock.patch.object(
            self.gateway,
            "proxy",
            side_effect=deploy_pause.MaintenancePaused(deploy_pause.MESSAGE_EN),
        ):
            st, hdr, body = self.request("/offline/gm?format=json")
            self.assertEqual(st, 503)
            self.assertTrue(hdr["Content-Type"].startswith("application/json"))
            self.assertEqual(json.loads(body), deploy_pause.json_error())

        # Bob gets a distinct X-GoodMorning-Owner, only sees Bob's content, and replaying Alice's ETag returns 200
        token, _ = self.store.anonymous("gm.example.test")
        pre = self.store.session(token, "gm.example.test")
        token, _, _ = self.store.login(
            "bob", "temporary-bob-secret1", "gm.example.test", "192.0.2.2", pre
        )
        # Temporary password session gets 403 on JSON offline & bootstrap
        self.assertEqual(
            self.request("/api/ui/bootstrap", headers={"Cookie": COOKIE + "=" + token})[
                0
            ],
            403,
        )
        self.assertEqual(
            self.request(
                "/offline/gm?format=json", headers={"Cookie": COOKIE + "=" + token}
            )[0],
            403,
        )
        token, _ = self.store.change_password(
            self.store.session(token, "gm.example.test"),
            "temporary-bob-secret1",
            "permanent-bob-secret1",
            "192.0.2.2",
        )
        self.cookie = COOKIE + "=" + token
        for path in ("/api/offline/gm", "/offline/gm?format=json"):
            status, headers, raw = self.request(
                path,
                headers={
                    "Accept-Encoding": "identity",
                    "If-None-Match": alice_offline_etag,
                },
            )
            self.assertEqual(status, 200, path)
            self.assertNotEqual(headers["X-GoodMorning-Owner"], owner_alice)
            self.assertNotEqual(headers["ETag"], alice_offline_etag)
            bob_payload = json.loads(raw)
            self.assertEqual(bob_payload["greeting"], "Bob private morning briefing")
            self.assertNotIn(b"Rain after noon, two meetings", raw)

    def test_release_status_reads_release_key_for_unseen_badge(self):
        with mock.patch.object(
            ui_json,
            "release_info",
            return_value={
                "version": "hash-abc",
                "release": "0.95.0",
                "note": {"version": "0.95.0"},
                "notes": [{"version": "0.95.0"}],
            },
        ):
            unseen = ui_json._release_status("0.94.0", True)
            self.assertEqual(unseen["latest"], "0.95.0")
            self.assertTrue(unseen["has_unseen"])
            seen = ui_json._release_status("0.95.0", True)
            self.assertEqual(seen["latest"], "0.95.0")
            self.assertFalse(seen["has_unseen"])

    def test_news_block_checks_all_citations_for_cached_image(self):
        block = [
            "news",
            "AI",
            [
                [
                    "Cyberattack arrest",
                    "Summary line.",
                    [
                        ["Reuters", "https://www.reuters.com/world/story"],
                        ["The Guardian", "https://www.theguardian.com/world/story"],
                    ],
                ],
                [
                    "No image story",
                    "Another summary.",
                    [["Example", "https://example.org/plain"]],
                ],
            ],
        ]
        images = {
            "https://www.theguardian.com/world/story": {
                "src": "media/guardian.webp",
                "small_src": "/media/thumb-v1/guardian.webp",
                "width": 640,
                "height": 360,
                "small_width": 320,
                "alt": "Guardian photo",
            }
        }
        serialized = ui_json._news_block(block, images)
        self.assertEqual(
            serialized["stories"][0]["image"]["src"], "/media/guardian.webp"
        )
        self.assertEqual(
            serialized["stories"][0]["image"]["small_src"],
            "/media/thumb-v1/guardian.webp",
        )
        self.assertIsNone(serialized["stories"][1]["image"])


if __name__ == "__main__":
    unittest.main()
