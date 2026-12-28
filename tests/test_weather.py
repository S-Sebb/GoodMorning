"""Weather contract, caching, failure, and output tests; no real credentials."""

import contextlib
import io
import json
import os
import sys
import tempfile
import threading
import unittest
import urllib.error
from datetime import UTC, datetime
from pathlib import Path
from unittest.mock import patch

from support import TEMP_ROOT

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning import weather as w

NOW = datetime(2026, 10, 9, 9, tzinfo=UTC).timestamp()


def forecast(**daily):
    return {
        "timezone": "Europe/London",
        "current": {
            "time": "2026-10-09T10:00",
            "temperature_2m": 12,
            "weather_code": 0,
        },
        "daily": {
            "time": ["2026-10-09"],
            "temperature_2m_min": [9],
            "temperature_2m_max": [17],
            "weather_code": [0],
            "precipitation_probability_max": [10],
            "rain_sum": [0],
            "showers_sum": [0],
            "snowfall_sum": [0],
            **daily,
        },
    }


def hourly(wet=(21, 22, 23, 27)):
    """Two synthetic local days; rain at 03:00 (already past by 10:00) and from 21:00."""
    times = [f"2026-10-{9 + h // 24:02d}T{h % 24:02d}:00" for h in range(48)]
    return {
        "time": times,
        "temperature_2m": [8 + (h % 24) / 4 for h in range(48)],
        "precipitation_probability": [
            100 if h == 3 else 80 if h in wet else 5 for h in range(48)
        ],
    }


def model():
    return {
        "timezone": "Europe/London",
        "current": {
            "time": "2026-10-09T10:00",
            "us_aqi": 27,
            "european_aqi": 21,
            "pm2_5": 3.8,
            "ozone": 54,
        },
    }


def station():
    return {
        "status": "ok",
        "data": {
            "aqi": 60,
            "time": {"iso": "2026-10-09T09:00:00+00:00"},
            "iaqi": {"pm25": {"v": 60}},
            "city": {"name": "Test station", "url": "https://example.org/station"},
            "attributions": [{"name": "Test EPA", "url": "https://example.org"}],
        },
    }


class WeatherTests(unittest.TestCase):
    def test_runtime_flag_selects_profile_and_private_cache(self):
        runtime = Path(self.tmp.name) / "runtime"
        runtime.mkdir()
        (runtime / "profile.md").write_text("city: London, GB\n")
        output = io.StringIO()
        with (
            patch.object(w, "http_get_json", side_effect=self.provider),
            contextlib.redirect_stdout(output),
        ):
            self.assertEqual(w.main(["--secretary-dir", str(runtime), "--json"]), 0)
        self.assertEqual(json.loads(output.getvalue())["city"], "London")
        self.assertEqual(json.loads(output.getvalue())["country"], "GB")
        self.assertTrue(list((runtime / "cache/weather").glob("*.json")))

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.tmp.cleanup)
        clock_patch = patch.object(w.time, "time", return_value=NOW)
        self.clock = clock_patch.start()
        self.addCleanup(clock_patch.stop)
        self.env = patch.dict(os.environ, {}, clear=True)
        self.env.start()
        self.addCleanup(self.env.stop)
        self.calls = []

    def provider(self, url, **kwargs):
        self.calls.append(url)
        if "geocoding" in url:
            return {
                "results": [
                    {
                        "latitude": 51.5,
                        "longitude": -0.12,
                        "name": "London",
                        "country_code": "GB",
                    }
                ]
            }
        if "air-quality" in url:
            return model()
        if "waqi" in url:
            return station()
        return forecast()

    def run_cli(self, *args, provider=None):
        stdout, stderr = io.StringIO(), io.StringIO()
        with (
            patch.object(w, "http_get_json", side_effect=provider or self.provider),
            contextlib.redirect_stdout(stdout),
            contextlib.redirect_stderr(stderr),
        ):
            code = w.main(
                [
                    "--cache-dir",
                    self.tmp.name,
                    "--profile",
                    self.tmp.name + "/missing",
                    *args,
                ]
            )
        return code, stdout.getvalue(), stderr.getvalue()

    def test_cold_warm_refresh_and_no_cache(self):
        for flags, count in (([], 3), ([], 0), (["--refresh"], 3), (["--no-cache"], 3)):
            self.calls.clear()
            code, text, _ = self.run_cli("--city", "London, GB", "--json", *flags)
            self.assertEqual(code, 0)
            self.assertEqual(len(self.calls), count)
            out = json.loads(text)
            self.assertEqual(out["aqi"]["us_aqi"], 27)
            self.assertEqual(out["country"], "GB")
            self.assertEqual(out["cache_state"], "cached" if count == 0 else "live")

    def test_independent_expiry(self):
        self.run_cli("--city", "London")
        self.clock.return_value = NOW + w.WEATHER_TTL + 1
        self.calls.clear()
        self.run_cli("--city", "London")
        self.assertEqual(len(self.calls), 1)
        self.assertIn("api.open-meteo.com/v1/forecast", self.calls[0])

    def test_coordinates_bypass_lookup_and_environment_label(self):
        os.environ["GM_CITY"] = "Wrong city"
        code, text, _ = self.run_cli("--lat", "51.5", "--lon", "-0.12", "--json")
        self.assertEqual(code, 0)
        self.assertEqual(len(self.calls), 2)
        self.assertEqual(json.loads(text)["city"], "51.5,-0.12")

    def test_coordinate_label_not_cached(self):
        self.run_cli("--lat", "51.5", "--lon", "-0.12", "--city", "First")
        _, text, _ = self.run_cli(
            "--lat", "51.5", "--lon", "-0.12", "--city", "Second", "--json"
        )
        self.assertEqual(json.loads(text)["city"], "Second")

    def test_invalid_inputs_do_not_fetch(self):
        for args in (
            ("--lat", "50"),
            ("--lon", "0"),
            ("--lat", "nan", "--lon", "0"),
            ("--lat", "91", "--lon", "0"),
            ("--timeout", "0"),
            ("--timeout", "inf"),
            ("--aqi-source", "waqi"),
            (),
        ):
            code, text, _ = self.run_cli(*args, "--json")
            self.assertEqual(code, 1)
            self.assertIn("error", json.loads(text))
        self.assertEqual(self.calls, [])

    def test_profile_and_environment_precedence(self):
        profile = Path(self.tmp.name) / "profile.md"
        profile.write_text("city: 'Paris, FR'\nregion: global\n")
        os.environ["GM_CITY"] = "Berlin, DE"
        self.run_cli("--profile", str(profile), "--city", "London, GB")
        self.assertIn("name=London&", self.calls[0])
        self.assertEqual(w.parse_profile(profile), ("Paris, FR", "global"))
        profile.write_text("city:\nregion: global\n")
        self.assertEqual(w.parse_profile(profile), ("", "global"))

    def test_qualified_city_filters_country_instead_of_using_first_match(self):
        candidates = {
            "results": [
                {
                    "name": "London",
                    "latitude": 42.98,
                    "longitude": -81.25,
                    "country_code": "CA",
                    "country": "Canada",
                    "admin1": "Ontario",
                },
                {
                    "name": "London",
                    "latitude": 51.5,
                    "longitude": -0.12,
                    "country_code": "GB",
                    "country": "United Kingdom",
                    "admin1": "England",
                },
                {
                    "name": "City of London",
                    "latitude": 51.51,
                    "longitude": -0.09,
                    "country_code": "GB",
                    "country": "United Kingdom",
                    "admin1": "England",
                },
            ]
        }
        with patch.object(w, "http_get_json", return_value=candidates) as fetch:
            result = w.openmeteo_geocode("London, England, United Kingdom")
        self.assertEqual(result["country"], "GB")
        self.assertIn("name=London&", fetch.call_args.args[0])

    def test_ambiguous_city_is_not_silently_resolved(self):
        candidates = {
            "results": [
                {
                    "name": "London",
                    "latitude": 42.98,
                    "longitude": -81.25,
                    "country_code": "CA",
                },
                {
                    "name": "London",
                    "latitude": 51.5,
                    "longitude": -0.12,
                    "country_code": "GB",
                },
            ]
        }
        with (
            patch.object(w, "http_get_json", return_value=candidates),
            self.assertRaisesRegex(w.WeatherError, "ambiguous"),
        ):
            w.openmeteo_geocode("London")

    def test_geocode_language_order_matches_script(self):
        self.assertEqual(w._geocode_languages("上海")[0], "zh")
        self.assertEqual(w._geocode_languages("Москва")[0], "ru")
        self.assertEqual(w._geocode_languages("London")[0], "en")
        self.assertEqual(w._geocode_languages("Shanghai, CN")[-1], "zh")

    def test_cjk_city_resolves_when_english_index_has_no_match(self):
        shanghai = {
            "results": [
                {
                    "name": "上海",
                    "latitude": 31.22,
                    "longitude": 121.45,
                    "country_code": "CN",
                    "country": "中国",
                    "admin1": "上海市",
                }
            ]
        }

        def provider(url, **kwargs):
            self.calls.append(url)
            if "language=en" in url:
                return {}
            return shanghai

        with patch.object(w, "http_get_json", side_effect=provider):
            result = w.openmeteo_geocode("上海, 上海市, CN")
        self.assertEqual(result["country"], "CN")
        self.assertEqual(result["latitude"], 31.22)
        self.assertIn("language=zh", self.calls[0])

    def test_ascii_city_falls_back_to_second_language(self):
        hit = {
            "results": [
                {
                    "name": "Testville",
                    "latitude": 1.0,
                    "longitude": 2.0,
                    "country_code": "GB",
                }
            ]
        }

        def provider(url, **kwargs):
            self.calls.append(url)
            return {} if "language=en" in url else hit

        with patch.object(w, "http_get_json", side_effect=provider):
            result = w.openmeteo_geocode("Testville")
        self.assertEqual(result["latitude"], 1.0)
        self.assertEqual(len(self.calls), 2)

    def test_qualifier_mismatch_tries_next_language(self):
        english = {
            "results": [
                {
                    "name": "London",
                    "latitude": 51.5,
                    "longitude": -0.12,
                    "country_code": "GB",
                    "country": "United Kingdom",
                    "admin1": "England",
                }
            ]
        }
        chinese = {
            "results": [
                {
                    "name": "倫敦",
                    "latitude": 51.5,
                    "longitude": -0.12,
                    "country_code": "GB",
                    "country": "英国",
                    "admin1": "英格兰",
                }
            ]
        }

        def provider(url, **kwargs):
            return chinese if "language=zh" in url else english

        with patch.object(w, "http_get_json", side_effect=provider):
            result = w.openmeteo_geocode("London, 英格兰, GB")
        self.assertEqual(result["country"], "GB")

    def test_unknown_city_fails_after_every_language_index(self):
        for city in ("不存在的城市", "NoSuchCityXYZ"):
            with (
                patch.object(w, "http_get_json", return_value={}) as fetch,
                self.assertRaises(w.WeatherError),
            ):
                w.openmeteo_geocode(city)
            self.assertEqual(fetch.call_count, len(w._geocode_languages(city)))

    def test_afternoon_rain_despite_clear_current_conditions(self):
        for change in (
            {"weather_code": [61], "precipitation_probability_max": [30]},
            {"rain_sum": [2], "precipitation_probability_max": [None]},
            {"precipitation_probability_max": [80]},
        ):
            with patch.object(w, "http_get_json", return_value=forecast(**change)):
                out = w.fetch_openmeteo("Test", 0, 0)
            self.assertEqual(out["condition"], "clear")
            self.assertEqual(out["rain"], "yes")

    def test_rain_code_with_low_probability_is_not_rain(self):
        for change in (
            {"weather_code": [61], "precipitation_probability_max": [5]},
            {
                "weather_code": [51],
                "rain_sum": [0.4],
                "precipitation_probability_max": [0],
            },
        ):
            with patch.object(w, "http_get_json", return_value=forecast(**change)):
                out = w.fetch_openmeteo("Test", 0, 0)
            self.assertEqual(out["rain"], "no")
            self.assertNotIn("umbrella", out["advice"])

    def test_daily_snow_is_not_rain(self):
        with patch.object(
            w,
            "http_get_json",
            return_value=forecast(
                weather_code=[73], snowfall_sum=[3], precipitation_probability_max=[90]
            ),
        ):
            out = w.fetch_openmeteo("Test", 0, 0)
        self.assertEqual(out["rain"], "no")
        self.assertTrue(out["snow"])

    def test_missing_rain_facts_are_unknown(self):
        with patch.object(
            w,
            "http_get_json",
            return_value=forecast(
                weather_code=[None],
                rain_sum=[None],
                showers_sum=[None],
                precipitation_probability_max=[None],
            ),
        ):
            out = w.fetch_openmeteo("Test", 0, 0)
        self.assertEqual(out["rain"], "unknown")

    def test_bad_weather_schema_and_old_day_fail_cleanly(self):
        for data in (
            {},
            {"current": []},
            forecast(time=["2026-10-08"]),
            forecast(rain_sum=["bad"]),
            forecast(weather_code="bad"),
            forecast(precipitation_probability_max=[101]),
        ):
            code, text, _ = self.run_cli(
                "--city",
                "Test",
                "--no-cache",
                "--json",
                provider=lambda url, **kw: (
                    self.provider(url, **kw) if "geocoding" in url else data
                ),
            )
            self.assertEqual(code, 1)
            self.assertIn("error", json.loads(text))

    def test_malformed_and_old_current_timestamps_rejected(self):
        for stamp in (123, "bad", "2026-10-09T00:00"):
            data = forecast()
            data["current"]["time"] = stamp
            with (
                patch.object(w, "http_get_json", return_value=data),
                self.assertRaises(w.WeatherError),
            ):
                w.fetch_openmeteo("Test", 0, 0)

    def test_valid_json_with_bad_cache_schema_is_refetched(self):
        cache = w.Cache(Path(self.tmp.name) / "weather")
        cache.directory.mkdir()
        cache.write("geocode:test", {"version": 1, "fetched_at": NOW, "data": {}})
        code, _, _ = self.run_cli("--city", "Test")
        self.assertEqual(code, 0)
        self.assertEqual(len(self.calls), 3)

    def test_aqi_mode_changes_do_not_reuse_wrong_source(self):
        os.environ["WAQI_TOKEN"] = "fake-test-token"
        self.run_cli("--city", "Test", "--aqi-source", "off")
        for source, expected in (
            ("open-meteo", "open-meteo/cams-model"),
            ("waqi", "waqi-station"),
        ):
            _, text, _ = self.run_cli(
                "--city", "Test", "--aqi-source", source, "--json"
            )
            self.assertEqual(json.loads(text)["aqi"]["source"], expected)

    def test_forecast_cache_does_not_hide_model_failure(self):
        self.run_cli("--city", "Test", "--aqi-source", "off")

        def provider(url, **kwargs):
            raise w.WeatherError("HTTP 503")

        code, text, _ = self.run_cli("--city", "Test", provider=provider)
        self.assertEqual(code, 0)
        self.assertIn("AQI unavailable", text)

    def test_aqi_failure_visible_without_failing_weather(self):
        def provider(url, **kwargs):
            if "air-quality" in url:
                raise w.WeatherError("HTTP 429")
            return self.provider(url, **kwargs)

        code, text, _ = self.run_cli("--city", "Test", provider=provider)
        self.assertEqual(code, 0)
        self.assertIn("AQI unavailable", text)
        self.assertIn("HTTP 429", text)

    def test_model_failure_uses_station_and_preserves_error(self):
        os.environ["WAQI_TOKEN"] = "fake-test-token"

        def provider(url, **kwargs):
            if "air-quality" in url:
                raise w.WeatherError("HTTP 503")
            return self.provider(url, **kwargs)

        code, text, _ = self.run_cli("--city", "Test", "--json", provider=provider)
        out = json.loads(text)
        self.assertEqual(code, 0)
        self.assertEqual(out["aqi"]["source"], "waqi-station")
        self.assertIn("error", out["aqi"]["model"])

    def test_station_indexes_attribution_and_live_only(self):
        os.environ["WAQI_TOKEN"] = "fake-test-token"
        for _ in range(2):
            code, text, _ = self.run_cli("--city", "Test", "--json")
            st = json.loads(text)["aqi"]["station"]
            self.assertEqual(code, 0)
            self.assertEqual(st["pm25_subindex"], 60)
            self.assertNotIn("pm25", st)
            self.assertEqual(st["attributions"][0]["name"], "Test EPA")
        self.assertEqual(sum("waqi" in url for url in self.calls), 2)
        for path in Path(self.tmp.name).rglob("*.json"):
            self.assertNotIn("fake-test-token", path.read_text())
            self.assertNotIn("Test station", path.read_text())

    def test_station_failure_kept_with_healthy_model(self):
        os.environ["WAQI_TOKEN"] = "fake-test-token"

        def provider(url, **kwargs):
            if "waqi" in url:
                return {"status": "error", "data": "fake-test-token must not leak"}
            return self.provider(url, **kwargs)

        _, text, _ = self.run_cli("--city", "Test", "--json", provider=provider)
        self.assertIn("error", json.loads(text)["aqi"]["station"])
        self.assertNotIn("fake-test-token", text)

    def test_old_station_observation_rejected(self):
        data = station()
        data["data"]["time"]["iso"] = "2026-10-08T09:00:00+00:00"
        with (
            patch.object(w, "http_get_json", return_value=data),
            self.assertRaisesRegex(w.WeatherError, "older than"),
        ):
            w.fetch_aqi_waqi(lat=0, lon=0, token="fake")

    def test_aqi_off_skips_all_air_requests(self):
        os.environ["WAQI_TOKEN"] = "fake"
        code, text, _ = self.run_cli("--city", "Test", "--aqi-source", "off", "--json")
        self.assertEqual(code, 0)
        self.assertIsNone(json.loads(text)["aqi"])
        self.assertEqual(len(self.calls), 2)

    def test_sources_execute_concurrently(self):
        barrier = threading.Barrier(2)

        def provider(url, **kwargs):
            if "geocoding" not in url:
                barrier.wait(timeout=2)
            return self.provider(url, **kwargs)

        self.assertEqual(self.run_cli("--city", "Test", provider=provider)[0], 0)

    def test_stale_fallback_expires_and_never_crosses_local_midnight(self):
        self.run_cli("--city", "Test")

        def offline(url, **kwargs):
            raise w.WeatherError("network unavailable or timed out")

        self.clock.return_value = NOW + 3601
        code, text, _ = self.run_cli("--city", "Test", provider=offline)
        self.assertEqual(code, 0)
        self.assertIn("STALE", text)
        self.clock.return_value = NOW + w.STALE_LIMIT + 1
        self.assertEqual(self.run_cli("--city", "Test", provider=offline)[0], 1)
        # Less than six hours old, but the local calendar day has changed.
        cache = w.Cache(Path(self.tmp.name) / "midnight")
        self.clock.return_value = datetime(2026, 10, 9, 22, 30, tzinfo=UTC).timestamp()
        cache.get(
            "test",
            lambda: {"date": "2026-10-09", "timezone": "Europe/London"},
            1800,
            w.STALE_LIMIT,
            True,
        )
        self.clock.return_value += 3600
        with self.assertRaises(w.WeatherError):
            cache.get("test", lambda: offline(""), 1800, w.STALE_LIMIT, True)

    def test_refresh_with_providers_down_returns_usable_cache_as_stale(self):
        self.run_cli("--city", "Test", "--aqi-source", "off")

        def offline(url, **kwargs):
            raise w.WeatherError("network unavailable or timed out")

        code, text, _ = self.run_cli(
            "--city",
            "Test",
            "--aqi-source",
            "off",
            "--refresh",
            "--json",
            provider=offline,
        )
        out = json.loads(text)
        self.assertEqual(code, 0)
        self.assertEqual(out["cache_state"], "stale")
        self.assertEqual(out["fetched_at"], w.utc_time(NOW))
        self.assertEqual(out["temp_c"], 12)

    def test_corrupt_cache_and_write_failure_are_best_effort(self):
        cache = w.Cache(self.tmp.name)
        cache.path("x").write_text("{broken")
        self.assertEqual(cache.get("x", lambda: {"value": 1}, 60)["value"], 1)
        with patch.object(w.os, "replace", side_effect=OSError("disk full")):
            self.assertEqual(cache.get("y", lambda: {"value": 2}, 60)["value"], 2)
        self.assertEqual(len(list(Path(self.tmp.name).glob("*"))), 1)

    def test_cache_does_not_write_errors_or_future_clock_entries(self):
        cache = w.Cache(self.tmp.name)
        with self.assertRaises(w.WeatherError):
            cache.get("x", lambda: (_ for _ in ()).throw(w.WeatherError("fail")), 60)
        self.assertEqual(list(Path(self.tmp.name).iterdir()), [])
        cache.get("x", lambda: {"value": 1}, 60)
        self.clock.return_value = NOW - 1
        self.assertEqual(cache.get("x", lambda: {"value": 2}, 60)["value"], 2)

    def test_http_retry_policy_and_url_secret_redaction(self):
        url = "https://example.org/?token=fake-test-token"
        for status, attempts in ((429, 1), (401, 1), (503, 2)):
            with (
                patch.object(
                    w.urllib.request,
                    "urlopen",
                    side_effect=urllib.error.HTTPError(url, status, "bad", {}, None),
                ) as request,
                patch.object(w.time, "sleep"),
            ):
                with self.assertRaises(w.WeatherError) as error:
                    w.http_get_json(url)
                self.assertEqual(request.call_count, attempts)
                self.assertNotIn("fake-test-token", str(error.exception))

    def test_network_retry_and_invalid_json(self):
        with (
            patch.object(
                w.urllib.request,
                "urlopen",
                side_effect=urllib.error.URLError("secret URL"),
            ) as request,
            patch.object(w.time, "sleep"),
        ):
            with self.assertRaisesRegex(w.WeatherError, "network"):
                w.http_get_json("https://example.org")
            self.assertEqual(request.call_count, 2)
        with patch.object(
            w.urllib.request,
            "urlopen",
            return_value=contextlib.nullcontext(io.StringIO("not JSON")),
        ) as request:
            with self.assertRaisesRegex(w.WeatherError, "JSON"):
                w.http_get_json("https://example.org")
            self.assertEqual(request.call_count, 1)

    def test_http_payload_is_bounded(self):
        with (
            patch.object(
                w.urllib.request,
                "urlopen",
                return_value=contextlib.nullcontext(
                    io.BytesIO(b"x" * (w.MAX_RESPONSE_BYTES + 1))
                ),
            ),
            self.assertRaisesRegex(w.WeatherError, "too large"),
        ):
            w.http_get_json("https://example.org")

    def frame_output(self, now=NOW):
        data = forecast()
        data["hourly"] = hourly()
        data["daily"].update(
            sunrise=["2026-10-09T07:30", "2026-10-10T07:32"],
            sunset=["2026-10-09T18:00", "2026-10-10T17:58"],
        )
        with patch.object(w, "http_get_json", return_value=data):
            out = w.fetch_openmeteo("Test", 51.5, -0.12)
        out.update(latitude=51.5, longitude=-0.12)
        air = {
            "source": "open-meteo/cams-model",
            "hourly": {"time": data["hourly"]["time"], "us_aqi": [30] * 48},
        }
        return out, w.forecast_frame(out, air, now=now)

    def test_frame_judges_rain_from_the_hours_ahead_not_the_whole_day(self):
        out, frame = self.frame_output()  # 10:00 in London: the 03:00 rain has passed.
        self.assertEqual((frame["start"], frame["past"]), ("2026-10-09T06:00", 4))
        self.assertEqual(frame["sun"], [["sunrise", 1.5], ["sunset", 12.0]])
        self.assertEqual(frame["night"], [[0, 1.5], [12.0, 18]])
        self.assertTrue(frame["links"]["forecast"].endswith("#api_response"))
        w.apply_frame(out, frame)
        self.assertEqual(out["ahead"]["rain_from"], "21:00")
        self.assertEqual(out["precip_prob_pct"], 80)
        self.assertEqual(
            out["advice"], "umbrella for after 21:00; cool, bring a jacket."
        )
        out.update(cache_state="live", aqi=None, aqi_source="off", warnings=[])
        self.assertIn(
            "10:00–24:00: 10.5..13.8C, dry until 21:00, then rain likely (rain chance up to 80%)",
            w.brief(out),
        )

    def test_current_drizzle_in_a_dry_hour_follows_the_frame(self):
        out, frame = self.frame_output()
        out["condition"] = "light drizzle"
        w.apply_frame(out, frame)
        self.assertIsNone(out["condition"])
        out.update(cache_state="live", aqi=None, aqi_source="off", warnings=[])
        self.assertIn("Europe/London: 12C; 10:00–24:00:", w.brief(out))
        out["condition"] = "light drizzle"
        frame["past"] = 15  # 21:00 is wet, so drizzle now agrees with the frame.
        w.apply_frame(out, frame)
        self.assertEqual(out["condition"], "light drizzle")
        self.assertIn(
            "Europe/London: 12C; 21:00–24:00: 13.2..13.8C, rain likely now, light drizzle (rain",
            w.brief(out),
        )

    def test_late_frame_runs_to_noon_and_dry_hours_mean_no_umbrella(self):
        out, frame = self.frame_output(
            datetime(2026, 10, 9, 22, tzinfo=UTC).timestamp()
        )
        self.assertEqual((frame["start"], frame["past"]), ("2026-10-09T18:00", 5))
        self.assertEqual(frame["night"], [[0, 13.53]])
        w.apply_frame(out, frame)
        self.assertEqual(
            (out["ahead"]["rain_from"], out["ahead"]["rain_until"]), ("23:00", "00:00")
        )
        frame["hours"] = [[10, 5, 30]] * 18
        w.apply_frame(out, frame)
        self.assertEqual(out["rain"], "no")
        self.assertNotIn("umbrella", out["advice"])

    def tomorrow(self, wet=(), code=3, snow=0, temps=None):
        data = forecast(
            time=["2026-10-09", "2026-10-10"],
            weather_code=[0, code],
            snowfall_sum=[0, snow],
        )
        data["hourly"] = hourly(wet)
        if temps:
            data["hourly"]["temperature_2m"] = temps
        with patch.object(w, "http_get_json", return_value=data):
            out = w.fetch_openmeteo("Test", 51.5, -0.12)
        out.update(latitude=51.5, longitude=-0.12, cache_state="live", day="2026-10-10")
        out["frame"] = w.forecast_frame(out, None, day="2026-10-10")
        out["outlook"] = w.outlook(out, out["frame"], "2026-10-10")
        return out

    def test_tomorrow_card_reads_its_whole_day_not_tonight(self):
        out = self.tomorrow()  # Tonight's 21:00 rain is not tomorrow's.
        self.assertEqual(
            out["outlook"],
            ["outlook", 10, 14, "cloud", ["dry"], None, None, [["jacket"]]],
        )
        self.assertEqual(
            w.brief(out),
            "Test tomorrow (2026-10-10, 06:00–24:00 Europe/London): 10..14C. Dry all day. "
            "Get ready tonight: jacket or warm sweater. [Open-Meteo]",
        )

    def test_tomorrow_rain_shapes_and_umbrella(self):
        for wet, sky, bring in (
            ((45, 46, 47), ["from", "rain", "21:00"], ["umbrella-after", "21:00"]),
            (range(30, 35), ["until", "rain", "11:00"], ["umbrella"]),
            ((37, 38, 39), ["between", "rain", "13:00", "16:00"], ["umbrella"]),
            ((31, 40), ["on-off", "rain", "07:00"], ["umbrella"]),
            (range(24, 48), ["all", "rain"], ["umbrella"]),
        ):
            card = self.tomorrow(wet)["outlook"]
            self.assertEqual((card[3], card[4], card[7][-1]), ("rain", sky, bring))
        self.assertEqual(
            w.outlook_text(self.tomorrow((45, 46, 47))["outlook"])["bring"],
            ["Jacket or warm sweater", "Umbrella if you're out after 21:00"],
        )

    def test_tomorrow_heads_up_comparison_and_clothing(self):
        cold = [-2 + (h % 24) / 6 for h in range(48)]
        card = self.tomorrow((30, 31), code=73, snow=1, temps=cold)["outlook"]
        self.assertEqual(
            card[3:],
            [
                "snow",
                ["until", "snow", "08:00"],
                None,
                "snow",
                [["winter-coat"], ["boots"]],
            ],
        )
        self.assertEqual(self.tomorrow(temps=cold)["outlook"][6], "ice")
        hot = [20 + (h // 24) * 8 + (h % 24) / 3 for h in range(48)]
        card = self.tomorrow(code=95, temps=hot)[
            "outlook"
        ]  # A storm code without a likely-wet hour is no storm.
        self.assertEqual(
            card[3:], ["cloud", ["dry"], "much-warmer", "heat", [["light-clothes"]]]
        )
        self.assertEqual(
            self.tomorrow((40,), code=95, temps=hot)["outlook"][6], "storm"
        )
        cooler = [16 - (h // 24) * 4 + (h % 24) / 4 for h in range(48)]
        self.assertEqual(
            self.tomorrow(temps=cooler, wet=(30,))["outlook"][5:],
            ["cooler", None, [["light-jacket"], ["umbrella"]]],
        )
        wet_cold = [2 + (h % 24) / 4 for h in range(48)]
        self.assertEqual(
            self.tomorrow((30,), temps=wet_cold)["outlook"][7],
            [["warm-coat"], ["umbrella"], ["waterproof-shoes"]],
        )

    def test_tomorrow_read_carries_only_its_card_and_chart_and_fails_beyond_the_forecast(
        self,
    ):
        def provider(url, **kwargs):
            if "air-quality" in url:
                self.calls.append(url)
                return {
                    **model(),
                    "hourly": {
                        "time": hourly()["time"],
                        "us_aqi": [30 + h % 24 for h in range(48)],
                    },
                }
            if "geocoding" in url or "waqi" in url:
                return self.provider(url)
            data = forecast(
                time=["2026-10-09", "2026-10-10"],
                weather_code=[0, 0],
                snowfall_sum=[0, 0],
            )
            data["hourly"] = hourly()
            return data

        os.environ["WAQI_TOKEN"] = "test-token"
        code, text, _ = self.run_cli(
            "--city", "Test", "--day", "2026-10-10", provider=provider
        )
        self.assertEqual(code, 0)
        self.assertIn(
            "tomorrow (2026-10-10, 06:00–24:00 Europe/London): 10..14C. Dry all day.",
            text,
        )
        # A station reading is live only; the model's forecast covers tomorrow's air.
        self.assertFalse(any("waqi" in url for url in self.calls))
        code, text, _ = self.run_cli(
            "--city", "Test", "--day", "2026-10-10", "--json", provider=provider
        )
        read = json.loads(text)
        self.assertTrue(
            {"rain", "advice", "condition", "aqi", "hourly"}.isdisjoint(read)
        )
        frame = read["frame"]
        self.assertEqual(
            (frame["start"], frame["past"], frame["hours"][0]),
            ("2026-10-10T06:00", 0, [9.5, 5, 36]),
        )
        self.assertEqual(
            frame["as_of"], {"forecast": ["10:00", False], "air": ["10:00", False]}
        )
        code, _, error = self.run_cli(
            "--city", "Test", "--day", "2026-10-11", provider=provider
        )
        self.assertEqual(
            (code, error.strip()), (1, "error: no forecast for 2026-10-11")
        )
        with self.assertRaises(SystemExit):
            self.run_cli("--day", "tomorrow")

    def test_tomorrow_without_hourly_data_keeps_its_daily_range(self):
        def provider(url, **kwargs):
            if "geocoding" in url or "air-quality" in url:
                return self.provider(url)
            return forecast(
                time=["2026-10-09", "2026-10-10"],
                temperature_2m_min=[9, 4],
                temperature_2m_max=[17, 12],
                weather_code=[0, 61],
                precipitation_probability_max=[10, 70],
                snowfall_sum=[0, 0],
            )

        code, text, _ = self.run_cli(
            "--city", "Test", "--day", "2026-10-10", "--json", provider=provider
        )
        read = json.loads(text)
        self.assertEqual(code, 0)
        self.assertNotIn("frame", read)
        self.assertEqual(
            read["outlook"],
            [
                "outlook",
                4,
                12,
                "rain",
                ["likely", "rain"],
                "cooler",
                None,
                [["jacket"], ["layers"], ["umbrella"]],
            ],
        )
        self.assertEqual(w.outlook_text(read["outlook"])["sky"], "Rain likely")
        code, text, _ = self.run_cli(
            "--city", "Test", "--day", "2026-10-10", "--no-cache", provider=provider
        )
        self.assertIn(
            "(2026-10-10, Europe/London): 4..12C (daily range; no hourly forecast). Rain likely.",
            text,
        )

    def test_tomorrow_without_a_rain_chance_or_code_keeps_its_range_and_says_rain_is_unknown(
        self,
    ):
        def provider(url, **kwargs):
            if "geocoding" in url or "air-quality" in url:
                return self.provider(url)
            return forecast(
                time=["2026-10-09", "2026-10-10"],
                temperature_2m_min=[9, 4],
                temperature_2m_max=[17, 12],
                weather_code=[0, None],
                precipitation_probability_max=[10, None],
                snowfall_sum=[0, 0],
            )

        code, text, _ = self.run_cli(
            "--city", "Test", "--day", "2026-10-10", "--json", provider=provider
        )
        self.assertEqual(code, 0)
        card = json.loads(text)["outlook"]
        self.assertEqual(card[1:5], [4, 12, "cloud", ["unknown"]])
        self.assertNotIn(["umbrella"], card[7])
        self.assertEqual(w.outlook_text(card)["sky"], "Rain unknown")

    def test_frame_needs_every_local_hour_and_only_air_may_be_missing(self):
        data = {**forecast(), "hourly": hourly()}
        with patch.object(w, "http_get_json", return_value=data):
            out = w.fetch_openmeteo("Test", 51.5, -0.12)
        out.update(latitude=51.5, longitude=-0.12)
        times = data["hourly"]["time"]
        air = {"hourly": {"time": times, "us_aqi": [30] * 48}}
        gap = {
            "hourly": {"time": times[:12] + times[13:], "us_aqi": [30] * 47}
        }  # No 12:00 air reading.
        frame = w.forecast_frame(out, gap, now=NOW)
        self.assertEqual(
            (len(frame["hours"]), frame["hours"][7]), (18, [11.2, 5, None])
        )
        self.assertEqual(w.forecast_frame(out, air, now=NOW)["hours"][7][2], 30)
        # Without 12:00 the next day's 00:00 would fill the 18th slot and every later hour would sit an hour early.
        for key in ("time", "temp", "prob"):
            del out["hourly"][key][12]
        self.assertIsNone(w.forecast_frame(out, air, now=NOW))

    def test_morning_frame_says_when_its_forecast_and_air_were_current(self):
        def provider(url, fail_air=False, **kwargs):
            if fail_air and "air-quality" in url:
                raise w.WeatherError("HTTP 429")
            if "geocoding" in url or "air-quality" in url:
                return self.provider(url)
            return {**forecast(), "hourly": hourly()}

        code, text, _ = self.run_cli("--city", "Test", "--json", provider=provider)
        self.assertEqual(
            json.loads(text)["frame"]["as_of"],
            {"forecast": ["10:00", False], "air": ["10:00", False]},
        )
        code, text, _ = self.run_cli(
            "--city",
            "Test",
            "--json",
            "--no-cache",
            provider=lambda url, **kw: provider(url, fail_air=True),
        )
        self.assertEqual(
            json.loads(text)["frame"]["as_of"]["air"], None
        )  # A failed AQI read has no time to show.

    def test_missing_hourly_data_keeps_the_daily_judgement(self):
        with patch.object(
            w,
            "http_get_json",
            return_value=forecast(precipitation_probability_max=[80]),
        ):
            out = w.fetch_openmeteo("Test", 0, 0)
        self.assertIsNone(w.forecast_frame(out, None, now=NOW))
        self.assertEqual(out["rain"], "yes")
        code, text, _ = self.run_cli("--city", "Test", "--json")
        self.assertNotIn("frame", json.loads(text))
        self.assertNotIn("hourly", json.loads(text))

    def test_widget_reads_the_account_city_and_returns_only_the_frame(self):
        runtime = Path(self.tmp.name) / "runtime"
        runtime.mkdir()

        def provider(url, **kwargs):
            data = self.provider(url, **kwargs)
            if "api.open-meteo.com/v1/forecast" in url:
                data["hourly"] = hourly()
                data["daily"].update(
                    sunrise=["2026-10-09T07:30", "2026-10-10T07:32"],
                    sunset=["2026-10-09T18:00", "2026-10-10T17:58"],
                )
            return data

        with patch.object(w, "http_get_json", side_effect=provider):
            self.assertEqual(
                w.widget(runtime), {"error": "Forecast unavailable"}
            )  # No city saved yet.
            (runtime / "profile.md").write_text("city: London, GB\n")
            result = w.widget(runtime)
        self.assertEqual(set(result), {"city", "frame"})
        self.assertEqual(
            (result["city"], result["frame"]["start"]), ("London", "2026-10-09T06:00")
        )

    def test_aqi_thresholds_and_missing_model_value(self):
        for value, level in (
            (50, "good"),
            (51, "moderate"),
            (101, "unhealthy for sensitive groups"),
            (151, "unhealthy"),
            (201, "very unhealthy"),
            (301, "hazardous"),
        ):
            self.assertEqual(w.aqi_level(value), level)
        data = model()
        data["current"]["us_aqi"] = None
        with (
            patch.object(w, "http_get_json", return_value=data),
            self.assertRaises(w.WeatherError),
        ):
            w.fetch_aqi_openmeteo(0, 0)

    def _china_provider(
        self,
        *,
        fail_goodair=False,
        fail_cma=False,
        fail_openmeteo=False,
        alarms=None,
        goodair_overrides=None,
        timezone="Asia/Shanghai",
        cma_last_update="2026/10/09 16:45",
        cma_day_code=7,
        cma_night_code=2,
        openmeteo_time="2026-10-09T17:00",
    ):
        # 2026-10-09T09:00Z is 2026-10-09T17:00+08:00 in Asia/Shanghai (15:00+06:00 in Asia/Urumqi).
        sh_times = [f"2026-10-{9 + h // 24:02d}T{h % 24:02d}:00" for h in range(48)]

        def provider(url, **kwargs):
            self.calls.append(url)
            if "geocoding" in url:
                return {
                    "results": [
                        {
                            "latitude": 31.23,
                            "longitude": 121.47,
                            "name": "上海",
                            "country_code": "CN",
                            "country": "中国",
                            "admin1": "上海市",
                        }
                    ]
                }
            if "weather.cma.cn/api/map/weather" in url:
                if fail_cma:
                    raise w.WeatherError("HTTP 503")
                return {
                    "code": 0,
                    "data": {
                        "city": [
                            ["58367", "徐家汇", "中国", 1, 31.19, 121.43],
                            ["54433", "朝阳", "中国", 1, 39.95, 116.50],
                            ["51463", "乌鲁木齐", "中国", 1, 43.79, 87.65],
                        ]
                    },
                }
            if "weather.cma.cn/api/weather/view" in url:
                if fail_cma:
                    raise w.WeatherError("HTTP 503")
                sid = "51463" if "51463" in url else "58367"
                sname = "乌鲁木齐" if sid == "51463" else "徐家汇"
                return {
                    "code": 0,
                    "data": {
                        "location": {
                            "id": sid,
                            "name": sname,
                            "path": f"中国, {sname}",
                        },
                        "lastUpdate": cma_last_update,
                        "now": {
                            "temperature": 20.4,
                            "humidity": 89.0,
                            "precipitation": 0.0,
                        },
                        "daily": [
                            {
                                "date": "2026/10/09",
                                "low": 17.0,
                                "high": 27.0,
                                "dayCode": cma_day_code,
                                "dayText": "小雨" if cma_day_code == 7 else "晴",
                                "nightCode": cma_night_code,
                                "nightText": "阴" if cma_night_code == 2 else "多云",
                            },
                            {
                                "date": "2026/10/10",
                                "low": 11.0,
                                "high": 22.0,
                                "dayCode": 2,
                                "dayText": "阴",
                                "nightCode": 7,
                                "nightText": "小雨",
                            },
                        ],
                        "alarm": alarms or [],
                    },
                }
            if "goodairapp.com/api/v1/near" in url:
                if fail_goodair:
                    raise w.WeatherError("HTTP 503")
                payload = {
                    "found": True,
                    "distance_km": 6,
                    "city": "Shanghai",
                    "region": "China",
                    "aqi": 34,
                    "scale": "China AQI",
                    "us_aqi": 77,
                    "main_pollutant": "PM2.5",
                    "stations": 19,
                    "measured_at": "2026-10-09T08:00:00.000Z",
                    "url": "https://goodairapp.com/air-quality/china/shanghai/",
                }
                if goodair_overrides:
                    payload.update(goodair_overrides)
                return payload
            if "waqi" in url:
                return {
                    "status": "ok",
                    "data": {
                        "aqi": 74,
                        "time": {"iso": "2026-10-09T16:00:00+08:00"},
                        "iaqi": {"pm25": {"v": 74}},
                        "city": {
                            "name": "Shanghai (上海)",
                            "url": "https://aqicn.org/city/shanghai",
                        },
                        "attributions": [
                            {
                                "name": "Shanghai Environment Monitoring Center",
                                "url": "https://sthj.sh.gov.cn/",
                            }
                        ],
                    },
                }
            if "air-quality" in url:
                return {
                    "timezone": timezone,
                    "current": {
                        "time": openmeteo_time,
                        "us_aqi": 158,
                        "european_aqi": 110,
                        "pm2_5": 125.0,
                        "ozone": 12.0,
                    },
                    "hourly": {"time": sh_times, "us_aqi": [158] * 48},
                }
            if fail_openmeteo:
                raise w.WeatherError("HTTP 503")
            return {
                "timezone": timezone,
                "current": {
                    "time": openmeteo_time,
                    "temperature_2m": 23.0,
                    "weather_code": 0,
                },
                "daily": {
                    "time": ["2026-10-09", "2026-10-10"],
                    "temperature_2m_min": [18.0, 14.0],
                    "temperature_2m_max": [29.0, 27.0],
                    "weather_code": [95, 3],
                    "precipitation_probability_max": [47, 25],
                    "rain_sum": [1.8, 0.0],
                    "showers_sum": [0.0, 0.0],
                    "snowfall_sum": [0.0, 0.0],
                    "sunrise": ["2026-10-09T06:38", "2026-10-10T06:39"],
                    "sunset": ["2026-10-09T16:51", "2026-10-10T16:51"],
                },
                "hourly": {
                    "time": sh_times,
                    "temperature_2m": [20.0 + (h % 12) * 0.5 for h in range(48)],
                    "precipitation_probability": [
                        47 if h == 20 else 10 for h in range(48)
                    ],
                },
            }

        return provider

    def test_china_prefers_cma_and_goodair_over_cams_and_keeps_truthful_frame(self):
        provider = self._china_provider(
            alarms=[
                {
                    "title": "上海市气象台发布大雾黄色预警",
                    "signaltype": "大雾",
                    "signallevel": "黄色",
                }
            ]
        )
        code, text, _ = self.run_cli(
            "--city", "上海, 上海市, CN", "--json", provider=provider
        )
        self.assertEqual(code, 0)
        out = json.loads(text)
        # Never calls CAMS when ground-station AQI succeeds.
        self.assertFalse(any("air-quality" in url for url in self.calls))
        # Weather enriches current temp/alerts from CMA while hourly frame remains the single rain source.
        self.assertEqual(out["provider"], "cma+open-meteo")
        self.assertEqual(out["temp_c"], 20.4)
        self.assertEqual((out["temp_min_c"], out["temp_max_c"]), (17.0, 27.0))
        self.assertEqual(out["rain"], "no")
        self.assertIsNone(out["condition"])
        self.assertNotIn("umbrella", out["advice"])
        # Open-Meteo and CMA timestamps/cache states stay separate and truthful.
        self.assertEqual(out["time"], "2026-10-09T17:00")
        self.assertEqual(out["station"]["id"], "58367")
        self.assertEqual(out["station"]["observed_at"], "2026-10-09T16:45")
        self.assertEqual(out["station"]["cache_state"], "live")
        self.assertEqual(out["alarms"][0]["title"], "上海市气象台发布大雾黄色预警")
        # Ground-station AQI from Good Air / CNEMC with both US and China AQI.
        self.assertEqual(out["aqi"]["source"], "goodair-station")
        self.assertEqual(out["aqi"]["us_aqi"], 77)
        self.assertEqual(out["aqi"]["china_aqi"], 34)
        # Frame keeps live station reading in air_now and never fabricates CAMS hourly AQI.
        frame = out["frame"]
        self.assertEqual(frame["air_now"], {"us": 77, "cn": 34})
        self.assertTrue(all(row[2] is None for row in frame["hours"]))
        self.assertEqual(
            frame["links"]["air"], "https://goodairapp.com/air-quality/china/shanghai/"
        )
        self.assertEqual(frame["as_of"]["forecast"], ["17:00", False])
        self.assertEqual(frame["as_of"]["air"], ["16:00", False])
        # Brief stays consistent with hourly frame (never contradicts card) and keeps alerts + station tag.
        summary = w.brief(out)
        self.assertIn("dry (rain chance up to 47%)", summary)
        self.assertNotIn("forecast by CMA", summary)
        self.assertNotIn("CMA official daily:", summary)
        self.assertIn("[CMA · 徐家汇 / Open-Meteo]", summary)
        self.assertIn("Alert: 上海市气象台发布大雾黄色预警", summary)
        self.assertIn(
            "AQI US 77 moderate (China AQI 34) [Good Air / CNEMC station; 16:00]",
            summary,
        )

    def test_china_xinjiang_converts_cma_timestamp_and_uses_local_hour(self):
        # 2026-10-09T11:30Z is 19:30 in Asia/Shanghai (night) but 17:30 in Asia/Urumqi (day).
        xinjiang_now = datetime(2026, 10, 9, 11, 30, tzinfo=UTC).timestamp()
        provider = self._china_provider(
            timezone="Asia/Urumqi",
            openmeteo_time="2026-10-09T17:00",
            cma_last_update="2026/10/09 19:30",
            cma_day_code=0,  # clear (day)
            cma_night_code=2,  # overcast (night)
            goodair_overrides={"measured_at": "2026-10-09T11:00:00.000Z"},
        )
        with patch.object(w.time, "time", return_value=xinjiang_now):
            code, text, _ = self.run_cli(
                "--lat",
                "43.79",
                "--lon",
                "87.65",
                "--city",
                "Urumqi",
                "--json",
                provider=provider,
            )
        self.assertEqual(code, 0)
        out = json.loads(text)
        self.assertEqual(out["timezone"], "Asia/Urumqi")
        self.assertEqual(out["time"], "2026-10-09T17:00")
        self.assertEqual(out["frame"]["as_of"]["forecast"], ["17:00", False])
        self.assertEqual(out["station"]["id"], "51463")
        self.assertEqual(out["station"]["observed_at"], "2026-10-09T17:30")
        self.assertEqual(out["station"]["cache_state"], "live")
        # Converted local hour is 17 (daytime), so dayCode=0 ("clear") wins over nightCode=2 ("overcast").
        self.assertEqual(out["condition"], "clear")

    def test_china_openmeteo_failure_falls_back_to_standalone_cma_for_today_and_tomorrow(
        self,
    ):
        provider = self._china_provider(
            fail_openmeteo=True,
            alarms=[{"title": "上海市气象台发布暴雨蓝色预警"}],
        )
        code, text, _ = self.run_cli(
            "--city", "上海, 上海市, CN", "--json", provider=provider
        )
        self.assertEqual(code, 0)
        out = json.loads(text)
        self.assertEqual(out["provider"], "cma")
        self.assertEqual(out["time"], "2026-10-09T16:45")
        self.assertEqual(out["temp_c"], 20.4)
        self.assertEqual((out["temp_min_c"], out["temp_max_c"]), (17.0, 27.0))
        self.assertEqual(out["rain"], "yes")
        self.assertFalse(out["snow"])
        self.assertEqual(out["condition"], "light rain")
        self.assertEqual(out["daily_condition"], "light rain")
        self.assertIn("2026-10-10", out["days"])
        self.assertEqual(out["alarms"][0]["title"], "上海市气象台发布暴雨蓝色预警")
        self.assertEqual(out["station"]["observed_at"], "2026-10-09T16:45")
        self.assertEqual(out["station"]["cache_state"], "live")
        self.assertIn("take umbrella", out["advice"])
        self.assertEqual(out["cache_state"], "live")
        self.assertTrue(out["fetched_at"])
        self.assertNotIn("frame", out)
        self.assertIn("weather: HTTP 503", out["warnings"])
        summary = w.brief(out)
        self.assertIn("[CMA · 徐家汇]", summary)
        self.assertIn("Warning: weather: HTTP 503", summary)

        # --day also builds tomorrow's daily-range outlook from CMA when Open-Meteo fails.
        code, text, _ = self.run_cli(
            "--city",
            "上海, 上海市, CN",
            "--day",
            "2026-10-10",
            "--json",
            provider=provider,
        )
        self.assertEqual(code, 0)
        tmrw = json.loads(text)
        self.assertEqual(tmrw["provider"], "cma")
        self.assertNotIn("frame", tmrw)
        self.assertEqual(tmrw["outlook"][1:5], [11, 22, "rain", ["likely", "rain"]])
        self.assertEqual(tmrw["outlook"][5], "cooler")
        self.assertIn("weather: HTTP 503", tmrw["warnings"])
        tmrw_brief = w.brief(tmrw)
        self.assertIn("[CMA · 徐家汇]", tmrw_brief)
        self.assertIn("Warning: weather: HTTP 503", tmrw_brief)

        # When both Open-Meteo and CMA fail, still exits 1.
        code, _, err = self.run_cli(
            "--city",
            "上海, 上海市, CN",
            "--no-cache",
            provider=self._china_provider(fail_openmeteo=True, fail_cma=True),
        )
        self.assertEqual(code, 1)
        self.assertIn("weather unavailable: HTTP 503", err)

        # Coordinate-only mainland China request also falls back to CMA when Open-Meteo fails,
        # unless --region global explicitly opts out.
        code, text, _ = self.run_cli(
            "--lat",
            "31.23",
            "--lon",
            "121.47",
            "--json",
            "--no-cache",
            provider=provider,
        )
        self.assertEqual(code, 0)
        coord_out = json.loads(text)
        self.assertEqual(coord_out["provider"], "cma")
        self.assertEqual(coord_out["station"]["id"], "58367")
        self.assertEqual(coord_out["aqi"]["source"], "goodair-station")
        self.assertIn("weather: HTTP 503", coord_out["warnings"])

        code, _, err = self.run_cli(
            "--lat",
            "31.23",
            "--lon",
            "121.47",
            "--region",
            "global",
            "--no-cache",
            provider=provider,
        )
        self.assertEqual(code, 1)
        self.assertIn("weather unavailable: HTTP 503", err)

        # Named Xinjiang fallback preserves geocoded Asia/Urumqi timezone for local time and day/night condition.
        xinjiang_now = datetime(2026, 10, 9, 11, 30, tzinfo=UTC).timestamp()
        base_urumqi = self._china_provider(
            fail_openmeteo=True,
            cma_last_update="2026/10/09 19:30",
            cma_day_code=0,
            cma_night_code=2,
            goodair_overrides={"measured_at": "2026-10-09T11:00:00.000Z"},
        )

        def urumqi_provider(url, **kwargs):
            if "geocoding" in url:
                self.calls.append(url)
                return {
                    "results": [
                        {
                            "latitude": 43.79,
                            "longitude": 87.65,
                            "name": "Urumqi",
                            "country_code": "CN",
                            "country": "China",
                            "admin1": "Xinjiang",
                            "timezone": "Asia/Urumqi",
                        }
                    ]
                }
            return base_urumqi(url, **kwargs)

        with patch.object(w.time, "time", return_value=xinjiang_now):
            code, text, _ = self.run_cli(
                "--city",
                "Urumqi, CN",
                "--json",
                "--no-cache",
                provider=urumqi_provider,
            )
        self.assertEqual(code, 0)
        u_out = json.loads(text)
        self.assertEqual(u_out["provider"], "cma")
        self.assertEqual(u_out["timezone"], "Asia/Urumqi")
        self.assertEqual(u_out["time"], "2026-10-09T17:30")
        self.assertEqual(u_out["station"]["observed_at"], "2026-10-09T17:30")
        self.assertEqual(u_out["condition"], "clear")

    def test_china_tomorrow_with_frame_tags_openmeteo_and_omits_cams_for_coords_too(
        self,
    ):
        # Named CN city --day with Open-Meteo frame tags [Open-Meteo] and omits CAMS.
        code, text, _ = self.run_cli(
            "--city",
            "上海, 上海市, CN",
            "--day",
            "2026-10-10",
            "--json",
            provider=self._china_provider(),
        )
        self.assertEqual(code, 0)
        named = json.loads(text)
        self.assertIn("frame", named)
        self.assertTrue(all(row[2] is None for row in named["frame"]["hours"]))
        self.assertIsNone(named["frame"]["as_of"]["air"])
        self.assertNotIn("air_now", named["frame"])
        self.assertTrue(w.brief(named).endswith("[Open-Meteo]"))

        # Coordinate-only --day resolving to Asia/Shanghai stays consistent: omits CAMS in auto mode.
        code, text, _ = self.run_cli(
            "--lat",
            "31.23",
            "--lon",
            "121.47",
            "--day",
            "2026-10-10",
            "--json",
            "--no-cache",
            provider=self._china_provider(),
        )
        self.assertEqual(code, 0)
        coord = json.loads(text)
        self.assertIn("frame", coord)
        self.assertTrue(all(row[2] is None for row in coord["frame"]["hours"]))
        self.assertIsNone(coord["frame"]["as_of"]["air"])
        self.assertNotIn("air_now", coord["frame"])
        self.assertTrue(w.brief(coord).endswith("[Open-Meteo]"))

    def test_explicit_region_global_opts_out_of_china_routing_while_profile_does_not(
        self,
    ):
        # CLI --region global opts out of CMA and Good Air even for a CN city.
        code, text, _ = self.run_cli(
            "--city",
            "上海, 上海市, CN",
            "--region",
            "global",
            "--json",
            "--no-cache",
            provider=self._china_provider(),
        )
        self.assertEqual(code, 0)
        out = json.loads(text)
        self.assertEqual(out["provider"], "open-meteo")
        self.assertEqual(out["aqi"]["source"], "open-meteo/cams-model")
        self.assertFalse(any("weather.cma.cn" in url for url in self.calls))
        self.assertFalse(any("goodairapp.com" in url for url in self.calls))

        # CLI --region global also opts out for mainland China coordinates.
        self.calls.clear()
        code, text, _ = self.run_cli(
            "--lat",
            "31.23",
            "--lon",
            "121.47",
            "--region",
            "global",
            "--json",
            "--no-cache",
            provider=self._china_provider(),
        )
        self.assertEqual(code, 0)
        out = json.loads(text)
        self.assertEqual(out["provider"], "open-meteo")
        self.assertEqual(out["aqi"]["source"], "open-meteo/cams-model")
        self.assertFalse(any("weather.cma.cn" in url for url in self.calls))
        self.assertFalse(any("goodairapp.com" in url for url in self.calls))

        # profile.md region: global does NOT override an explicit CN --city.
        profile = Path(self.tmp.name) / "profile.md"
        profile.write_text("city: Paris, FR\nregion: global\n", encoding="utf-8")
        self.calls.clear()
        code, text, _ = self.run_cli(
            "--profile",
            str(profile),
            "--city",
            "上海, 上海市, CN",
            "--json",
            "--no-cache",
            provider=self._china_provider(),
        )
        self.assertEqual(code, 0)
        out = json.loads(text)
        self.assertEqual(out["provider"], "cma+open-meteo")
        self.assertEqual(out["aqi"]["source"], "goodair-station")

        # profile.md region: mainland-china does NOT force China routing onto an explicit non-CN --city.
        profile.write_text(
            "city: Shanghai, CN\nregion: mainland-china\n", encoding="utf-8"
        )
        self.calls.clear()
        code, text, _ = self.run_cli(
            "--profile",
            str(profile),
            "--city",
            "London, GB",
            "--json",
            "--no-cache",
        )
        self.assertEqual(code, 0)
        out = json.loads(text)
        self.assertEqual(out["provider"], "open-meteo")
        self.assertEqual(out["aqi"]["source"], "open-meteo/cams-model")
        self.assertFalse(any("weather.cma.cn" in url for url in self.calls))
        self.assertFalse(any("goodairapp.com" in url for url in self.calls))

    def test_china_prefers_waqi_over_goodair_when_token_is_set(self):
        os.environ["WAQI_TOKEN"] = "fake-test-token"
        code, text, _ = self.run_cli(
            "--city", "上海, 上海市, CN", "--json", provider=self._china_provider()
        )
        self.assertEqual(code, 0)
        out = json.loads(text)
        self.assertEqual(out["aqi"]["source"], "waqi-station")
        self.assertEqual(out["aqi"]["us_aqi"], 74)
        self.assertEqual(out["frame"]["air_now"], {"us": 74})
        self.assertTrue(all(row[2] is None for row in out["frame"]["hours"]))
        self.assertEqual(
            out["frame"]["links"]["air"], "https://aqicn.org/city/shanghai"
        )

    def test_china_falls_back_to_cams_only_when_station_sources_fail(self):
        code, text, _ = self.run_cli(
            "--city",
            "上海, 上海市, CN",
            "--json",
            provider=self._china_provider(fail_goodair=True, fail_cma=True),
        )
        self.assertEqual(code, 0)
        out = json.loads(text)
        self.assertEqual(out["provider"], "open-meteo")
        self.assertEqual(out["aqi"]["source"], "open-meteo/cams-model")
        self.assertEqual(out["aqi"]["us_aqi"], 158)
        self.assertTrue(any(w_msg.startswith("goodair:") for w_msg in out["warnings"]))
        self.assertTrue(any(w_msg.startswith("cma:") for w_msg in out["warnings"]))

    def test_goodair_validation_rejects_stale_missing_or_distant_readings(self):
        for overrides in (
            {"found": False},
            {"distance_km": 120},
            {"measured_at": None},
            {"measured_at": "2026-10-08T08:00:00.000Z"},
            {"us_aqi": None},
        ):
            payload = {
                "found": True,
                "distance_km": 6,
                "city": "Shanghai",
                "region": "China",
                "aqi": 34,
                "scale": "China AQI",
                "us_aqi": 77,
                "measured_at": "2026-10-09T08:00:00.000Z",
                "url": "https://goodairapp.com/air-quality/china/shanghai/",
                **overrides,
            }
            with (
                patch.object(w, "http_get_json", return_value=payload),
                self.assertRaises(w.WeatherError),
            ):
                w.fetch_aqi_goodair(31.23, 121.47)

    def test_china_coordinates_without_city_detect_mainland_china_via_timezone(self):
        code, text, _ = self.run_cli(
            "--lat",
            "31.23",
            "--lon",
            "121.47",
            "--city",
            "Shanghai",
            "--json",
            provider=self._china_provider(),
        )
        self.assertEqual(code, 0)
        out = json.loads(text)
        self.assertEqual(out["provider"], "cma+open-meteo")
        self.assertEqual(out["aqi"]["source"], "goodair-station")
        self.assertEqual(out["frame"]["air_now"], {"us": 77, "cn": 34})

    def test_forecast_frame_aligns_continuous_wall_clock_hours_across_dst(self):
        from datetime import datetime, timedelta
        from zoneinfo import ZoneInfo

        ny = ZoneInfo("America/New_York")
        # Open-Meteo returns continuous wall-clock hours across DST nights (including 02:00 on
        # spring-forward and without repeating 01:00 on fall-back).
        for day, expected_hour in (
            ((2026, 3, 7), "2026-03-08T02:00"),
            ((2026, 10, 31), "2026-11-01T01:00"),
        ):
            base = datetime(*day, 18, 0)
            times = [
                (base + timedelta(hours=i)).strftime("%Y-%m-%dT%H:%M")
                for i in range(24)
            ]
            self.assertIn(expected_hour, times)
            out = {
                "timezone": "America/New_York",
                "latitude": 40.71,
                "longitude": -74.0,
                "hourly": {
                    "time": times,
                    "temp": [float(i) for i in range(24)],
                    "prob": [10] * 24,
                },
                "sun": [],
            }
            now = datetime(*day, 19, 0, tzinfo=ny).timestamp()
            frame = w.forecast_frame(out, None, now=now)
            self.assertIsNotNone(frame)
            self.assertEqual(
                frame["start"], f"{day[0]:04d}-{day[1]:02d}-{day[2]:02d}T18:00"
            )
            self.assertEqual(len(frame["hours"]), w.FRAME_HOURS)
            self.assertEqual(
                [h[0] for h in frame["hours"]], [float(i) for i in range(18)]
            )

    def test_forecast_frame_handles_spring_forward_dst_without_nonexistent_hour(self):
        from datetime import UTC, datetime, timedelta
        from zoneinfo import ZoneInfo

        ny = ZoneInfo("America/New_York")
        utc_start = datetime(2026, 3, 7, 18, 0, tzinfo=ny).astimezone(UTC)
        # Local-offset provider omits nonexistent 2026-03-08T02:00 on US spring-forward night.
        times = [
            (utc_start + timedelta(hours=i)).astimezone(ny).strftime("%Y-%m-%dT%H:%M")
            for i in range(24)
        ]
        self.assertNotIn("2026-03-08T02:00", times)
        self.assertIn("2026-03-08T03:00", times)
        # Rain starts at real 07:00 EDT; 03:00 EDT has temp 30.0.
        temps = [
            30.0 if t == "2026-03-08T03:00" else float(idx)
            for idx, t in enumerate(times)
        ]
        probs = [80 if t >= "2026-03-08T07:00" else 10 for t in times]
        out = {
            "timezone": "America/New_York",
            "latitude": 40.71,
            "longitude": -74.0,
            "hourly": {
                "time": times,
                "temp": temps,
                "prob": probs,
            },
            "sun": [["2026-03-08T07:20", "2026-03-08T18:55"]],
        }
        now = datetime(2026, 3, 7, 19, 0, tzinfo=ny).timestamp()
        frame = w.forecast_frame(out, None, now=now)
        self.assertIsNotNone(frame)
        self.assertEqual(frame["start"], "2026-03-07T18:00")
        self.assertEqual(len(frame["hours"]), w.FRAME_HOURS)
        # Nonexistent 02:00 (index 8) is filled from 03:00 (index 9), while every real hour keeps its true wall-clock slot.
        self.assertEqual(frame["hours"][8][0], 30.0)
        self.assertEqual(frame["hours"][9][0], 30.0)
        self.assertEqual(frame["hours"][12][1], 10)  # 06:00 dry
        self.assertEqual(frame["hours"][13][1], 80)  # 07:00 wet
        ahead = w.frame_ahead(frame)
        self.assertEqual(ahead["rain_from"], "07:00")
        self.assertEqual(frame["sun"], [["sunrise", 13.33]])

        # A truncated 17-hour fall-back feed (missing 11:00, even with repeated 01:00) must return None.
        fb_utc = datetime(2026, 10, 31, 18, 0, tzinfo=ny).astimezone(UTC)
        fb_times = [
            (fb_utc + timedelta(hours=i)).astimezone(ny).strftime("%Y-%m-%dT%H:%M")
            for i in range(18)
        ]
        self.assertNotIn("2026-11-01T11:00", fb_times)
        fb_out = {
            "timezone": "America/New_York",
            "latitude": 40.71,
            "longitude": -74.0,
            "hourly": {
                "time": fb_times,
                "temp": [10.0] * len(fb_times),
                "prob": [10] * len(fb_times),
            },
            "sun": [],
        }
        fb_now = datetime(2026, 10, 31, 19, 0, tzinfo=ny).timestamp()
        self.assertIsNone(w.forecast_frame(fb_out, None, now=fb_now))


if __name__ == "__main__":
    unittest.main()
