"""Account location search, validation, weather-cache sync, HTTP endpoints, and gateway proxy."""

import json
import sys
import tempfile
import unittest
from datetime import UTC, datetime
from pathlib import Path
from unittest.mock import patch
from urllib.error import HTTPError
from urllib.parse import parse_qs, urlparse
from urllib.request import Request, urlopen

from support import TEMP_ROOT, FakeChamber, GatewayFixture, start_server

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning import weather
from goodmorning.paths import WEB_ASSETS
from goodmorning.runtime_files import cache_path, profile_fields
from goodmorning.security.briefing_gateway import GET_ROUTES, POST_ROUTES
from goodmorning.web import language as ui
from goodmorning.web import location as site_location
from goodmorning.web.briefing_resources import Resources
from goodmorning.web.briefing_server import BrowserApp

SAMPLE_RESULTS = {
    "London": [
        {
            "name": "London",
            "admin1": "England",
            "country": "United Kingdom",
            "country_code": "GB",
            "timezone": "Europe/London",
            "latitude": 51.5085,
            "longitude": -0.1257,
            "population": 8961989,
        },
        {
            "name": "London",
            "admin1": "Ontario",
            "country": "Canada",
            "country_code": "CA",
            "timezone": "America/Toronto",
            "latitude": 42.9834,
            "longitude": -81.233,
            "population": 422324,
        },
    ],
    "Tokyo": [
        {
            "name": "Tokyo",
            "admin1": "Tokyo",
            "country": "Japan",
            "country_code": "JP",
            "timezone": "Asia/Tokyo",
            "latitude": 35.6895,
            "longitude": 139.6917,
            "population": 9733276,
        },
        {
            "name": "Tokyo",
            "admin1": "Central Province",
            "country": "Papua New Guinea",
            "country_code": "PG",
            "timezone": "Pacific/Port_Moresby",
            "latitude": -9.5,
            "longitude": 147.2,
            "population": None,
        },
    ],
    "Shanghai": [
        {
            "name": "Shanghai",
            "admin1": "Shanghai Municipality",
            "country": "China",
            "country_code": "CN",
            "timezone": "Asia/Shanghai",
            "latitude": 31.2222,
            "longitude": 121.4581,
            "population": 24874500,
        },
        {
            "name": "Shanghai",
            "admin1": "Alabama",
            "country": "United States",
            "country_code": "US",
            "timezone": "America/Chicago",
            "latitude": 34.8,
            "longitude": -87.1,
            "population": None,
        },
    ],
    "上海": [
        {
            "name": "上海",
            "admin1": "上海市",
            "country": "中国",
            "country_code": "CN",
            "timezone": "Asia/Shanghai",
            "latitude": 31.2222,
            "longitude": 121.4581,
            "population": 24874500,
        },
        {
            "name": "上海",
            "admin1": "浙江",
            "country": "中国",
            "country_code": "CN",
            "timezone": "Asia/Shanghai",
            "latitude": 30.1,
            "longitude": 120.2,
            "population": None,
        },
    ],
    "Cambridge": [
        {
            "name": "Cambridge",
            "admin1": "England",
            "country": "United Kingdom",
            "country_code": "GB",
            "timezone": "Europe/London",
            "latitude": 52.2,
            "longitude": 0.1167,
            "population": 145674,
        },
        {
            "name": "Cambridge",
            "admin1": "Massachusetts",
            "country": "United States",
            "country_code": "US",
            "timezone": "America/New_York",
            "latitude": 42.3751,
            "longitude": -71.1056,
            "population": 110402,
        },
    ],
}


def fake_geocode(url, timeout=8):
    name = parse_qs(urlparse(url).query).get("name", [""])[0]
    return {"results": SAMPLE_RESULTS.get(name, [])}


def http_json(url, body=None, headers=None):
    data = json.dumps(body).encode() if body is not None else None
    req = Request(
        url,
        data=data,
        headers={
            **({"Content-Type": "application/json"} if data is not None else {}),
            **(headers or {}),
        },
        method="POST" if data is not None else "GET",
    )
    try:
        with urlopen(req, timeout=5) as response:
            return response.status, json.loads(response.read())
    except HTTPError as error:
        return error.code, json.loads(error.read())


class LocationUnitTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def test_search_handles_country_aliases_space_hints_and_chinese(self):
        winter = datetime(2026, 1, 15, 12, 0, tzinfo=UTC)
        uk = site_location.search_locations(
            "London, UK", now=winter, fetcher=fake_geocode
        )
        self.assertEqual(len(uk), 1)
        self.assertEqual(uk[0]["city"], "London, England, GB")
        self.assertEqual(uk[0]["region"], "global")
        self.assertEqual(uk[0]["timezone"], "Europe/London")
        self.assertEqual(uk[0]["offset"], "UTC+00:00")

        spaced = site_location.search_locations(
            "London UK", now=winter, fetcher=fake_geocode
        )
        self.assertEqual([c["city"] for c in spaced], ["London, England, GB"])

        zh = site_location.search_locations("上海", now=winter, fetcher=fake_geocode)
        self.assertEqual(zh[0]["city"], "上海, 上海市, CN")
        self.assertEqual(zh[0]["label"], "上海, 中国")
        self.assertEqual(zh[0]["region"], "mainland-china")
        self.assertEqual(zh[0]["timezone"], "Asia/Shanghai")
        self.assertEqual(zh[0]["offset"], "UTC+08:00")

        sh_en = site_location.search_locations(
            "Shanghai, CN", now=winter, fetcher=fake_geocode
        )
        self.assertEqual(sh_en[0]["city"], "Shanghai, CN")
        self.assertEqual(sh_en[0]["label"], "Shanghai, China")

        with self.assertRaises(ValueError):
            site_location.search_locations("   ", fetcher=fake_geocode)

    def test_resolve_location_disambiguates_major_cities_and_rejects_ambiguous(self):
        tokyo = site_location.resolve_location("Tokyo", fetcher=fake_geocode)
        self.assertEqual(
            (tokyo["city"], tokyo["region"], tokyo["timezone"]),
            ("Tokyo, JP", "global", "Asia/Tokyo"),
        )
        shanghai = site_location.resolve_location("上海, 中国", fetcher=fake_geocode)
        self.assertEqual(
            (shanghai["city"], shanghai["region"], shanghai["timezone"]),
            ("上海, 上海市, CN", "mainland-china", "Asia/Shanghai"),
        )
        with self.assertRaisesRegex(ValueError, "ambiguous_location"):
            site_location.resolve_location("Cambridge", fetcher=fake_geocode)
        with self.assertRaisesRegex(ValueError, "ambiguous_location"):
            site_location.resolve_location("London", fetcher=fake_geocode)
        with self.assertRaisesRegex(ValueError, "location_not_found"):
            site_location.resolve_location("Atlantis", fetcher=fake_geocode)

    def test_write_location_updates_city_region_timezone_and_warms_weather_cache(self):
        self.assertEqual(site_location.read_location(self.root), (False, None))
        with self.assertRaisesRegex(ValueError, "Initialize"):
            site_location.write_location(
                self.root,
                {"city": "Tokyo, JP", "timezone": "Asia/Tokyo", "country_code": "JP"},
            )

        (self.root / "profile.md").write_text(
            'city: "London, England, GB"\n'
            'region: "global"\n'
            'timezone: "Europe/London"\n'
            'news_country: "GB"\n'
            'holiday_countries: "GB-ENG"\n',
            encoding="utf-8",
        )
        saved = site_location.write_location(
            self.root,
            {
                "city": "Shanghai, Shanghai Municipality, CN",
                "country_code": "CN",
                "timezone": "Asia/Shanghai",
                "latitude": 31.2222,
                "longitude": 121.4581,
                "name": "Shanghai",
                "admin1": "Shanghai Municipality",
            },
            now=datetime(2026, 1, 15, 12, 0, tzinfo=UTC),
        )
        self.assertEqual(saved["city"], "Shanghai, Shanghai Municipality, CN")
        self.assertEqual(saved["region"], "mainland-china")
        self.assertEqual(saved["timezone"], "Asia/Shanghai")
        self.assertEqual(saved["offset"], "UTC+08:00")

        fields = profile_fields(self.root)
        self.assertEqual(fields["city"], "Shanghai, Shanghai Municipality, CN")
        self.assertEqual(fields["region"], "mainland-china")
        self.assertEqual(fields["timezone"], "Asia/Shanghai")
        # Independent preferences are preserved untouched.
        self.assertEqual(fields["news_country"], "GB")
        self.assertEqual(fields["holiday_countries"], "GB-ENG")

        # Weather geocode cache is warmed with exact coordinates.
        cached = weather.Cache(cache_path(self.root) / "weather").read(
            "geocode:v2:shanghai, shanghai municipality, cn"
        )
        self.assertIsNotNone(cached)
        self.assertEqual(
            (
                cached["data"]["latitude"],
                cached["data"]["longitude"],
                cached["data"]["country"],
            ),
            (31.2222, 121.4581, "CN"),
        )


class LocationServerTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        (self.root / "profile.md").write_text(
            'secretary_language: "English"\n'
            'city: "London, England, GB"\n'
            'region: "global"\n'
            'timezone: "Europe/London"\n'
            'news_country: "GB"\n',
            encoding="utf-8",
        )
        self.app = BrowserApp(
            self.root, now=lambda: datetime(2026, 12, 14, 20, 0, tzinfo=UTC)
        )
        self.server = start_server(self.app)
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)

    def test_get_search_and_post_location_endpoints_refresh_runtime_state(self):
        origin = f"http://127.0.0.1:{self.server.server_port}"
        status, current = http_json(origin + "/api/location")
        self.assertEqual(status, 200)
        self.assertTrue(current["initialized"])
        self.assertEqual(current["city"], "London, England, GB")
        self.assertEqual(current["timezone"], "Europe/London")

        with patch("goodmorning.weather.http_get_json", side_effect=fake_geocode):
            status, found = http_json(origin + "/api/location/search?q=Tokyo")
            self.assertEqual(status, 200)
            self.assertEqual(found["results"][0]["city"], "Tokyo, JP")

        # POST requires CSRF token.
        status, _ = http_json(
            origin + "/api/location",
            {"city": "Tokyo, JP", "timezone": "Asia/Tokyo", "country_code": "JP"},
        )
        self.assertEqual(status, 403)

        # Valid POST updates city, region, timezone, and live app.zone / app.today().
        status, updated = http_json(
            origin + "/api/location",
            {
                "city": "Tokyo, JP",
                "timezone": "Asia/Tokyo",
                "country_code": "JP",
                "latitude": 35.6895,
                "longitude": 139.6917,
            },
            headers={"X-Briefing-CSRF": self.app.csrf, "Origin": origin},
        )
        self.assertEqual(status, 200)
        self.assertEqual(updated["city"], "Tokyo, JP")
        self.assertEqual(updated["region"], "global")
        self.assertEqual(updated["timezone"], "Asia/Tokyo")
        self.assertEqual(updated["date"], "2026-12-15")
        self.assertEqual(self.app.zone, "Asia/Tokyo")
        self.assertEqual(self.app.today(), "2026-12-15")


class LocationGatewayAndMarkupTests(unittest.TestCase):
    def test_gateway_routes_and_resources_allow_location_assets_and_api(self):
        self.assertTrue(GET_ROUTES.fullmatch("/api/location"))
        self.assertTrue(GET_ROUTES.fullmatch("/api/location/search"))
        self.assertTrue(POST_ROUTES.fullmatch("/api/location"))
        self.assertTrue(GET_ROUTES.fullmatch("/location.js"))
        resources = Resources(WEB_ASSETS)
        self.assertIn("location.js", resources.urls)
        self.assertIn("icons/desk-location.svg", resources.urls)
        css = resources.paths[resources.urls["color-schemes.css"]].data.decode("utf-8")
        self.assertNotIn("icons/desk-location.svg", css)

    def test_gateway_proxies_location_only_when_authenticated(self):
        temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        (root / "profile.md").write_text(
            'secretary_language: "English"\ncity: "London, England, GB"\nregion: "global"\ntimezone: "Europe/London"\nnews_country: "GB"\n',
            encoding="utf-8",
        )
        fixture = GatewayFixture()
        fixture.setUp()
        self.addCleanup(fixture.doCleanups)
        fixture.permanent()
        app = BrowserApp(
            root, FakeChamber(), now=lambda: datetime(2026, 12, 14, 15, 0, tzinfo=UTC)
        )
        viewer = start_server(
            app, gateway_key=fixture.key, public_origins=("https://gm.example.test",)
        )
        self.addCleanup(viewer.server_close)
        self.addCleanup(viewer.shutdown)
        (fixture.root / "backends.json").write_text(
            json.dumps({fixture.id: {"port": viewer.server_port, "key": fixture.key}})
        )

        status, _, data = fixture.request("/api/location")
        self.assertEqual(status, 200)
        payload = json.loads(data)
        self.assertTrue(payload["initialized"])
        self.assertEqual(payload["city"], "London, England, GB")

        status, _, _ = fixture.request(
            "/api/location",
            body={
                "city": "Shanghai, Shanghai Municipality, CN",
                "country_code": "CN",
                "timezone": "Asia/Shanghai",
            },
            headers={"X-Briefing-CSRF": "wrong"},
            method="POST",
        )
        self.assertEqual(status, 403)

        status, _, data = fixture.request(
            "/api/location",
            body={
                "city": "Shanghai, Shanghai Municipality, CN",
                "country_code": "CN",
                "timezone": "Asia/Shanghai",
            },
            method="POST",
        )
        self.assertEqual(status, 200)
        saved = json.loads(data)
        self.assertEqual(saved["region"], "mainland-china")
        self.assertEqual(saved["timezone"], "Asia/Shanghai")
        self.assertEqual(profile_fields(root)["region"], "mainland-china")

        fixture.cookie = None
        status, _, _ = fixture.request("/api/location")
        self.assertEqual(status, 401)

    def test_account_and_local_viewer_include_location_form_but_signin_does_not(self):
        html = "<!doctype html><html><head></head><body><main></main></body></html>"
        signed_in = ui.page(
            html.replace("<main>", '<nav class="account-tools"></nav><main>'),
            "tok",
            avatars=True,
        )
        account = signed_in.split('id="account-menu"', 1)[1]
        self.assertIn('id="location-form"', account)
        self.assertIn('id="account-location"', account)
        self.assertIn('src="/location.js"', signed_in)

        local_viewer = ui.page(html, "tok", avatars=True)
        self.assertIn('id="location-form"', local_viewer.split('id="prefs-menu"', 1)[1])
        self.assertIn('src="/location.js"', local_viewer)

        sign_in = ui.page(html, "tok")
        self.assertNotIn('id="location-form"', sign_in)
        self.assertNotIn("/location.js", sign_in)


if __name__ == "__main__":
    unittest.main()
