"""Account time zone validation, API, gateway proxy, stale-zone refresh, and translations."""

import json
import sys
import tempfile
import unittest
from datetime import UTC, datetime
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import Request, urlopen
from zoneinfo import available_timezones

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
from support import TEMP_ROOT, FakeChamber, GatewayFixture, selected, start_server

from goodmorning.briefings.briefing_document import encode
from goodmorning.paths import WEB_ASSETS
from goodmorning.runtime_files import profile_fields
from goodmorning.security.briefing_gateway import GET_ROUTES, POST_ROUTES
from goodmorning.web import language as ui
from goodmorning.web import timezones
from goodmorning.web.briefing_resources import Resources
from goodmorning.web.briefing_server import BrowserApp


def http_json(url, *, method="GET", body=None, headers=None):
    req_headers = dict(headers or {})
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        req_headers.setdefault("Content-Type", "application/json")
    request = Request(url, data=data, headers=req_headers, method=method)
    try:
        with urlopen(request, timeout=10) as response:
            return response.status, json.loads(response.read().decode())
    except HTTPError as error:
        with error:
            return error.code, json.loads(error.read().decode())


class TimezoneTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        (self.root / "profile.md").write_text(
            'secretary_language: "English"\n'
            'city: "London, GB"\n'
            'timezone: "Europe/London"\n'
            'news_country: "GB"\n'
        )

    def test_validate_timezone_accepts_canonical_iana_and_rejects_invalid(self):
        for good in (
            "UTC",
            "Europe/London",
            "Asia/Shanghai",
            "Asia/Tokyo",
            "Asia/Kolkata",
            "America/New_York",
            "America/Argentina/Buenos_Aires",
            "Pacific/Auckland",
        ):
            self.assertEqual(timezones.validate_timezone(good), good)
        # Etc/UTC normalizes to canonical UTC
        self.assertEqual(timezones.validate_timezone("Etc/UTC"), "UTC")
        for bad in (
            "",
            "   ",
            None,
            123,
            True,
            "EST",
            "PST",
            "CST",
            "GMT",
            "UTC+8",
            "UTC+08:00",
            "Etc/GMT+8",
            "US/Eastern",
            "Asia/Calcutta",
            "localtime",
            "Factory",
            "Mars/Olympus",
            "../UTC",
            "Europe/London ",
            " Europe/London",
            "Europe/London\n",
        ):
            with self.assertRaises(ValueError, msg=repr(bad)):
                timezones.validate_timezone(bad)

    def test_list_zones_formats_dst_offsets_and_sorts_cleanly(self):
        winter = datetime(2026, 1, 15, 12, 0, tzinfo=UTC)
        summer = datetime(2026, 7, 15, 12, 0, tzinfo=UTC)
        common_w, zones_w = timezones.list_zones("Europe/London", now=winter)
        _, zones_s = timezones.list_zones("Europe/London", now=summer)
        by_id_w = {item["id"]: item for item in zones_w}
        by_id_s = {item["id"]: item for item in zones_s}

        self.assertIn("UTC", common_w)
        self.assertIn("Asia/Shanghai", common_w)
        self.assertEqual(by_id_w["Europe/London"]["offset"], "UTC+00:00")
        self.assertEqual(by_id_w["Europe/London"]["label"], "London")
        self.assertEqual(by_id_s["Europe/London"]["offset"], "UTC+01:00")
        self.assertEqual(by_id_w["America/New_York"]["offset"], "UTC−05:00")
        self.assertEqual(by_id_w["America/New_York"]["label"], "New York")
        self.assertEqual(by_id_s["America/New_York"]["offset"], "UTC−04:00")
        self.assertEqual(by_id_w["America/Los_Angeles"]["label"], "Los Angeles")
        self.assertEqual(
            by_id_w["America/Argentina/Buenos_Aires"]["label"],
            "Argentina / Buenos Aires",
        )
        self.assertEqual(by_id_w["Asia/Shanghai"]["offset"], "UTC+08:00")
        self.assertEqual(by_id_w["Asia/Hong_Kong"]["label"], "Hong Kong")
        self.assertEqual(by_id_w["Asia/Kolkata"]["offset"], "UTC+05:30")
        self.assertEqual(by_id_w["UTC"]["label"], "UTC")
        # Sorted by (minutes, id)
        keys = [(item["minutes"], item["id"]) for item in zones_w]
        self.assertEqual(keys, sorted(keys))

    def test_legacy_saved_timezones_remain_selectable_in_get_while_post_requires_canonical(
        self,
    ):
        summer = datetime(2026, 7, 15, 10, 0, tzinfo=UTC)
        installed = available_timezones()
        for legacy, resolved_offset, expected_label in (
            ("US/Eastern", "UTC−04:00", "US / Eastern"),
            ("Etc/GMT+8", "UTC−08:00", "Etc / GMT+8"),
            ("Asia/Calcutta", "UTC+05:30", "Asia / Calcutta"),
            ("Legacy/Unknown", "", "Legacy / Unknown"),
        ):
            with self.subTest(legacy=legacy):
                (self.root / "profile.md").write_text(
                    f'secretary_language: "English"\ncity: "New York, US"\ntimezone: "{legacy}"\nnews_country: "US"\n'
                )
                app = BrowserApp(self.root, FakeChamber(), now=lambda: summer)
                server = start_server(app)
                self.addCleanup(server.server_close)
                self.addCleanup(server.shutdown)
                origin = f"http://127.0.0.1:{server.server_port}"

                status, payload = http_json(origin + "/api/timezone")
                self.assertEqual(status, 200)
                self.assertTrue(payload["initialized"])
                self.assertEqual(payload["timezone"], legacy)
                by_id = {z["id"]: z for z in payload["zones"]}
                self.assertIn(legacy, by_id)
                self.assertEqual(by_id[legacy]["group"], "Current")
                expected_offset = resolved_offset if legacy in installed else ""
                self.assertEqual(by_id[legacy]["offset"], expected_offset)
                self.assertEqual(by_id[legacy]["label"], expected_label)

                csrf_headers = {"Origin": origin, "X-Briefing-CSRF": app.csrf}
                # Re-posting a legacy/alias/unresolvable zone is rejected; switching to a canonical zone succeeds.
                status, err = http_json(
                    origin + "/api/timezone",
                    method="POST",
                    body={"timezone": legacy},
                    headers=csrf_headers,
                )
                self.assertEqual(status, 400)
                self.assertEqual(err["error"], "Choose a time zone from the list.")

                status, updated = http_json(
                    origin + "/api/timezone",
                    method="POST",
                    body={"timezone": "America/New_York"},
                    headers=csrf_headers,
                )
                self.assertEqual(status, 200)
                self.assertEqual(updated["timezone"], "America/New_York")

    def test_write_timezone_persists_atomically_and_preserves_city(self):
        saved = timezones.write_timezone(self.root, "Asia/Tokyo")
        self.assertEqual(saved, "Asia/Tokyo")
        fields = profile_fields(self.root)
        self.assertEqual(fields["timezone"], "Asia/Tokyo")
        self.assertEqual(fields["city"], "London, GB")
        # Rejects missing profile.md cleanly
        empty = Path(self.temp.name) / "empty"
        empty.mkdir()
        self.assertEqual(timezones.read_timezone(empty), (False, None))
        with self.assertRaisesRegex(ValueError, "Initialize"):
            timezones.write_timezone(empty, "Asia/Tokyo")
        # Rejects symlink profile.md
        linked = Path(self.temp.name) / "linked"
        linked.mkdir()
        (linked / "profile.md").symlink_to(self.root / "profile.md")
        with self.assertRaisesRegex(ValueError, "Unsafe profile"):
            timezones.read_timezone(linked)
        with self.assertRaisesRegex(ValueError, "Unsafe profile"):
            timezones.write_timezone(linked, "Asia/Tokyo")

    def test_api_timezone_and_live_refresh_eliminate_stale_zone_cache(self):
        # 2026-07-15 10:00 UTC is daytime in Europe/London (11:00) and evening in Asia/Tokyo (19:00).
        fixed = datetime(2026, 7, 15, 10, 0, tzinfo=UTC)
        app = BrowserApp(self.root, FakeChamber(), now=lambda: fixed)
        day = app.today()
        (self.root / "daily").mkdir()
        (self.root / "daily" / f"{day}.gm.json").write_text(
            encode(
                {
                    "v": 1,
                    "greeting": "Morning",
                    "opening": "Hello",
                    "sections": [["notes", [["p", "Note"]]]],
                }
            )
        )
        first_page = app.page(day, "gm", False).decode()
        self.assertIn('data-zone="Europe/London"', first_page)
        self.assertEqual(app.chat_settings()["theme"], "gm")

        server = start_server(app)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        origin = f"http://127.0.0.1:{server.server_port}"

        status, payload = http_json(origin + "/api/timezone")
        self.assertEqual(status, 200)
        self.assertTrue(payload["initialized"])
        self.assertEqual(payload["timezone"], "Europe/London")
        self.assertTrue(any(z["id"] == "Asia/Tokyo" for z in payload["zones"]))

        # Missing CSRF is rejected
        status, _ = http_json(
            origin + "/api/timezone",
            method="POST",
            body={"timezone": "Asia/Tokyo"},
            headers={"Origin": origin},
        )
        self.assertEqual(status, 403)

        # Invalid timezone is rejected with 400
        csrf_headers = {"Origin": origin, "X-Briefing-CSRF": app.csrf}
        status, err = http_json(
            origin + "/api/timezone",
            method="POST",
            body={"timezone": "EST"},
            headers=csrf_headers,
        )
        self.assertEqual(status, 400)
        self.assertEqual(err["error"], "Choose a time zone from the list.")

        # Valid POST updates profile.md and immediately refreshes every surface without calling today() first
        status, updated = http_json(
            origin + "/api/timezone",
            method="POST",
            body={"timezone": "Asia/Tokyo"},
            headers=csrf_headers,
        )
        self.assertEqual(status, 200)
        self.assertEqual(updated["timezone"], "Asia/Tokyo")
        self.assertEqual(updated["theme"], "gn")
        self.assertEqual(app.zone, "Asia/Tokyo")
        self.assertEqual(profile_fields(self.root)["city"], "London, GB")

        # Briefing page cache invalidated on the same day; letter() and about-me and reminders stay in sync
        refreshed_page = app.page(day, "gm", False).decode()
        self.assertIn('data-zone="Asia/Tokyo"', refreshed_page)
        self.assertEqual(app.reminder_state()["timezone"], "Asia/Tokyo")
        self.assertEqual(app.chat_settings()["timezone"], "Asia/Tokyo")
        self.assertEqual(app.chat_settings()["theme"], "gn")

        status, day_info = http_json(origin + "/api/day")
        self.assertEqual((status, day_info["timezone"]), (200, "Asia/Tokyo"))

        # Direct profile.md edit is also immediately visible on app.zone without calling app.today()
        (self.root / "profile.md").write_text(
            'secretary_language: "English"\n'
            'city: "London, GB"\n'
            'timezone: "America/New_York"\n'
            'news_country: "GB"\n'
        )
        self.assertEqual(app.zone, "America/New_York")
        self.assertIn('data-zone="America/New_York"', app.letter("<body></body>")[0])

    def test_uninitialized_runtime_reports_initialized_false_and_rejects_post(self):
        empty = Path(self.temp.name) / "uninitialized"
        empty.mkdir()
        app = BrowserApp(empty)
        server = start_server(app)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        origin = f"http://127.0.0.1:{server.server_port}"

        status, payload = http_json(origin + "/api/timezone")
        self.assertEqual(status, 200)
        self.assertEqual(payload, {"initialized": False, "timezone": None})

        status, err = http_json(
            origin + "/api/timezone",
            method="POST",
            body={"timezone": "Asia/Tokyo"},
            headers={"Origin": origin, "X-Briefing-CSRF": app.csrf},
        )
        self.assertEqual(status, 400)
        self.assertIn("Initialize", err["error"])

    def test_gateway_proxies_timezone_with_auth_and_csrf_and_serves_assets(self):
        self.assertTrue(GET_ROUTES.fullmatch("/api/timezone"))
        self.assertTrue(POST_ROUTES.fullmatch("/api/timezone"))
        self.assertTrue(GET_ROUTES.fullmatch("/timezone.js"))
        resources = Resources(WEB_ASSETS)
        self.assertIn("timezone.js", resources.urls)
        self.assertIn("icons/desk-timezone.svg", resources.urls)
        css = resources.paths[resources.urls["color-schemes.css"]].data.decode()
        self.assertNotIn("icons/desk-timezone.svg", css)

        fixture = GatewayFixture()
        fixture.setUp()
        self.addCleanup(fixture.doCleanups)
        fixture.permanent()
        app = BrowserApp(
            self.root,
            FakeChamber(),
            now=lambda: datetime(2026, 7, 15, 10, 0, tzinfo=UTC),
        )
        viewer = start_server(
            app, gateway_key=fixture.key, public_origins=("https://gm.example.test",)
        )
        self.addCleanup(viewer.server_close)
        self.addCleanup(viewer.shutdown)
        (fixture.root / "backends.json").write_text(
            json.dumps({fixture.id: {"port": viewer.server_port, "key": fixture.key}})
        )

        # Signed-in GET works
        status, _, data = fixture.request("/api/timezone")
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(data)["timezone"], "Europe/London")

        # POST without CSRF is denied
        status, _, _ = fixture.request(
            "/api/timezone",
            body={"timezone": "Asia/Shanghai"},
            headers={"X-Briefing-CSRF": "wrong"},
            method="POST",
        )
        self.assertEqual(status, 403)

        # POST with valid session + CSRF persists through gateway to backend
        status, _, data = fixture.request(
            "/api/timezone", body={"timezone": "Asia/Shanghai"}, method="POST"
        )
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(data)["timezone"], "Asia/Shanghai")
        self.assertEqual(profile_fields(self.root)["timezone"], "Asia/Shanghai")

        # Signed-out GET is denied
        fixture.cookie = None
        status, _, _ = fixture.request("/api/timezone")
        self.assertEqual(status, 401)

    def test_account_and_settings_menus_and_translations(self):
        source = "<html><head></head><body><main></main></body></html>"
        signed_in = ui.page(
            source.replace(
                "</body>",
                '<nav class="account-tools" aria-label="Account"></nav></body>',
            ),
            "csrf",
        )
        account = signed_in.split('id="account-menu"', 1)[1]
        self.assertIn('id="timezone-form"', account)
        self.assertIn('id="account-timezone"', account)
        self.assertIn('id="timezone-device"', account)
        self.assertNotIn(
            'id="timezone-form"', signed_in.split('id="account-menu"', 1)[0]
        )
        self.assertIn('src="/timezone.js"', signed_in)

        # Local viewer keeps it in Settings; sign-in page omits it
        local_viewer = ui.page(source, "csrf", avatars=True)
        self.assertIn('id="timezone-form"', local_viewer.split('id="prefs-menu"', 1)[1])
        self.assertIn('src="/timezone.js"', local_viewer)
        sign_in = ui.page(source, "csrf")
        self.assertNotIn('id="timezone-form"', sign_in)
        self.assertNotIn("/timezone.js", sign_in)

        for key in (
            "Time zone",
            "Common time zones",
            "Current time zone",
            "Africa",
            "America",
            "Antarctica",
            "Arctic",
            "Asia",
            "Atlantic",
            "Australia",
            "Europe",
            "Indian",
            "Pacific",
            "Use this device’s time zone · {offset} {place}",
            "Saving time zone…",
            "Time zone saved.",
            "Time zone could not be saved. Try again.",
            "Choose a time zone from the list.",
            "Initialize your profile before changing the time zone.",
        ):
            self.assertTrue(ui.CATALOG.get(key, "").strip(), key)
        with selected(ui.CURRENT, "zh-CN"):
            self.assertEqual(ui.text("Time zone"), "时区")
            self.assertIn(
                "UTC+09:00 Tokyo",
                ui.text(
                    "Use this device’s time zone · {offset} {place}",
                    offset="UTC+09:00",
                    place="Tokyo",
                ),
            )


if __name__ == "__main__":
    unittest.main()
