#!/usr/bin/env python3
"""Fetch a compact daily weather brief, without an LLM or paid keys.

Open-Meteo weather and CAMS AQI are keyless globally. For mainland China,
official CMA ground-station observations/forecasts (weather.cma.cn) and
live CNEMC ground-station AQI (Good Air, or WAQI when WAQI_TOKEN is set)
are preferred over global models. Explicit coordinates bypass geocoding;
otherwise city comes from --city > GM_CITY/CITY > secretary/profile.md.
Use a qualified city (e.g. London, GB) or coordinates to avoid location
ambiguity.

Sources fetch concurrently and cache independently.
"""

import argparse
import hashlib
import http.client
import json
import math
import os
import re
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

TIMEOUT = 8
RAIN_WMO = {51, 53, 55, 56, 57, 61, 63, 65, 66, 67, 80, 81, 82, 95, 96, 97, 99}
SNOW_WMO = {71, 73, 75, 77, 85, 86}
STORM_WMO = {95, 96, 97, 99}
RAIN_SIGNAL_MIN_PROB = 30
WEATHER_TTL = 1800
AQI_TTL = 3600
STALE_LIMIT = 6 * 3600
GEOCODE_TTL = 30 * 86400
MAX_RESPONSE_BYTES = 256 * 1024
CMA_STATIONS_MAX_BYTES = 1024 * 1024
STATION_MAX_DISTANCE_KM = 80
FRAME_HOURS = 18
WET_HOUR_PROB = 50
CMA_HEADERS = {"User-Agent": "GoodMorning/1.0", "Referer": "https://weather.cma.cn/"}
# Standard China Meteorological Administration (CMA) weather codes mapped to WMO codes.
CMA_WMO = {
    0: 0,
    1: 2,
    2: 3,
    3: 80,
    4: 95,
    5: 96,
    6: 66,
    7: 61,
    8: 63,
    9: 65,
    10: 65,
    11: 65,
    12: 65,
    13: 85,
    14: 71,
    15: 73,
    16: 75,
    17: 75,
    18: 45,
    19: 66,
    20: 45,
    21: 61,
    22: 63,
    23: 65,
    24: 65,
    25: 65,
    26: 71,
    27: 73,
    28: 75,
    29: 45,
    30: 45,
    31: 45,
    32: 45,
    49: 45,
    53: 45,
    54: 45,
    55: 45,
    56: 45,
    57: 45,
    58: 45,
}
STATION_AQI_SOURCES = ("waqi-station", "goodair-station")
# The evening's card for tomorrow. Code decides each fact; these English phrases are
# also the page's translation keys, so the agent's read and the card say the same thing.
SKY_TEXT = {
    "dry": "Dry all day",
    # Without the day's hours, its rain chance or its weather code, only the range is known.
    "unknown": "Rain unknown",
    # Without the day's hours the card can't say when.
    "likely": {"rain": "Rain likely", "snow": "Snow likely"},
    "all": {"rain": "Rain likely all day", "snow": "Snow likely all day"},
    "until": {
        "rain": "Rain likely until about {time}",
        "snow": "Snow likely until about {time}",
    },
    "from": {
        "rain": "Dry until about {time}, then rain",
        "snow": "Dry until about {time}, then snow",
    },
    "between": {
        "rain": "Rain likely about {start}–{end}",
        "snow": "Snow likely about {start}–{end}",
    },
    "on-off": {
        "rain": "Rain on and off from about {time}",
        "snow": "Snow on and off from about {time}",
    },
}
COMPARE_TEXT = {
    "warmer": "A bit warmer than today",
    "much-warmer": "Much warmer than today",
    "cooler": "A bit cooler than today",
    "much-cooler": "Much cooler than today",
}
ALERT_TEXT = {
    "storm": "Thunderstorms possible: take care if you're outdoors.",
    "snow": "Snow expected: allow extra time for travel.",
    "ice": "Below freezing at times: watch for icy paths.",
    "heat": "A hot day: drink plenty of water.",
}
BRING_TEXT = {
    "winter-coat": "Winter coat, hat and gloves",
    "warm-coat": "Warm coat",
    "jacket": "Jacket or warm sweater",
    "light-jacket": "Long sleeves and a light jacket",
    "short-sleeves": "Short sleeves",
    "light-clothes": "Light, breathable clothes",
    "layers": "Layers you can take off",
    "umbrella": "Umbrella",
    "umbrella-after": "Umbrella if you're out after {time}",
    "waterproof-shoes": "Waterproof shoes",
    "boots": "Boots with grip",
}
CLOTHING = (
    (5, "winter-coat"),
    (10, "warm-coat"),
    (16, "jacket"),
    (22, "light-jacket"),
    (28, "short-sleeves"),
    (math.inf, "light-clothes"),
)

WMO_TEXT = {
    0: "clear",
    1: "mainly clear",
    2: "partly cloudy",
    3: "overcast",
    45: "fog",
    48: "icy fog",
    51: "light drizzle",
    53: "drizzle",
    55: "heavy drizzle",
    56: "freezing drizzle",
    57: "freezing drizzle",
    61: "light rain",
    63: "rain",
    65: "heavy rain",
    66: "freezing rain",
    67: "freezing rain",
    71: "light snow",
    73: "snow",
    75: "heavy snow",
    77: "snow grains",
    80: "light showers",
    81: "showers",
    82: "heavy showers",
    85: "snow showers",
    86: "snow showers",
    95: "thunderstorm",
    96: "storm with hail",
    97: "heavy thunderstorm",
    99: "storm with hail",
}
PRECIP_TEXT = {WMO_TEXT[code] for code in RAIN_WMO | SNOW_WMO}


class WeatherError(Exception):
    """A safe, URL-free error suitable for user-facing output."""


class PlaceError(WeatherError):
    """The geocoder answered, but the city names no single place."""


def http_get_json(url, headers=None, timeout=TIMEOUT, max_bytes=MAX_RESPONSE_BYTES):
    req = urllib.request.Request(
        url, headers=headers or {"User-Agent": "GoodMorning/1.0"}
    )
    for attempt in range(2):
        try:
            with urllib.request.urlopen(req, timeout=timeout) as r:
                body = r.read(max_bytes + 1)
            if len(body) > max_bytes:
                raise WeatherError("provider response too large")
            data = json.loads(body)
            if not isinstance(data, dict) or data.get("error"):
                raise WeatherError("invalid provider response")
            return data
        except urllib.error.HTTPError as e:
            e.close()
            if attempt == 0 and e.code in (500, 502, 503, 504):
                time.sleep(0.25)
                continue
            raise WeatherError(f"HTTP {e.code}") from None
        except (
            urllib.error.URLError,
            TimeoutError,
            OSError,
            http.client.HTTPException,
        ):
            if attempt == 0:
                time.sleep(0.25)
                continue
            raise WeatherError("network unavailable or timed out") from None
        except (ValueError, UnicodeError):
            raise WeatherError("invalid provider JSON") from None


def number(value):
    if value is None:
        return None
    if (
        isinstance(value, bool)
        or not isinstance(value, (int, float))
        or not math.isfinite(value)
    ):
        raise WeatherError("invalid numeric provider value")
    return value


def local_day(zone, now=None):
    try:
        return (
            datetime.fromtimestamp(time.time() if now is None else now, ZoneInfo(zone))
            .date()
            .isoformat()
        )
    except (ZoneInfoNotFoundError, ValueError, TypeError):
        raise WeatherError("invalid provider timezone") from None


def validate_current_time(value, zone):
    try:
        stamp = datetime.fromisoformat(value)
        if stamp.tzinfo is None:
            stamp = stamp.replace(tzinfo=ZoneInfo(zone))
        if not -3600 <= time.time() - stamp.timestamp() <= STALE_LIMIT:
            raise ValueError
    except (ValueError, TypeError, ZoneInfoNotFoundError):
        raise WeatherError(
            "current data timestamp missing or outside freshness limit"
        ) from None


def is_mainland_china(region="", country="", timezone=""):
    if str(region or "").strip().casefold() == "mainland-china":
        return True
    if str(country or "").strip().casefold() in ("cn", "chn", "china"):
        return True
    return str(timezone or "").strip() in ("Asia/Shanghai", "Asia/Urumqi")


def haversine_km(lat1, lon1, lat2, lon2):
    r = 6371.0
    p1, p2 = math.radians(lat1), math.radians(lat2)
    dp, dl = math.radians(lat2 - lat1), math.radians(lon2 - lon1)
    a = math.sin(dp / 2) ** 2 + math.cos(p1) * math.cos(p2) * math.sin(dl / 2) ** 2
    return 2 * r * math.asin(min(1.0, math.sqrt(a)))


def validate_cached(key, data):
    """Treat valid JSON with a broken normalized schema as a cache miss."""
    kind = key.split(":", 1)[0]
    fields = {
        "geocode": ("latitude", "longitude", "city"),
        "weather": (
            "date",
            "timezone",
            "time",
            "temp_c",
            "temp_min_c",
            "temp_max_c",
            "rain",
            "condition",
            "advice",
            "provider",
        ),
        "aqi": ("date", "timezone", "time", "us_aqi", "level", "source"),
        "cma": (
            "station_id",
            "station_name",
            "date",
            "timezone",
            "time",
            "temp_c",
            "daily",
        ),
        "cma-stations": ("stations",),
    }.get(kind, ())
    if any(field not in data for field in fields):
        raise WeatherError("invalid cache schema")
    for field in fields:
        if field in (
            "latitude",
            "longitude",
            "temp_c",
            "temp_min_c",
            "temp_max_c",
            "us_aqi",
        ):
            number(data[field])
        elif field in ("daily", "stations"):
            if not isinstance(data[field], list) or not data[field]:
                raise WeatherError("invalid cache schema")
        elif not isinstance(data[field], str):
            raise WeatherError("invalid cache schema")
    if kind == "geocode":
        validate_coordinates(data["latitude"], data["longitude"])
    elif kind == "weather":
        number(data.get("precip_prob_pct"))
        if data["rain"] not in ("yes", "no", "unknown"):
            raise WeatherError("invalid cache schema")
    elif kind == "aqi" and (data["us_aqi"] is None or data["us_aqi"] < 0):
        raise WeatherError("invalid cache schema")


class Cache:
    """Versioned, atomic, best-effort disk cache. Never persists credentials."""

    def __init__(self, directory, refresh=False):
        self.directory = Path(directory) if directory else None
        self.refresh = refresh

    def path(self, key):
        return self.directory / (hashlib.sha256(key.encode()).hexdigest() + ".json")

    def read(self, key):
        if self.directory:
            try:
                obj = json.loads(self.path(key).read_text(encoding="utf-8"))
                if (
                    isinstance(obj, dict)
                    and obj.get("version") == 1
                    and isinstance(obj.get("data"), dict)
                    and number(obj.get("fetched_at")) is not None
                ):
                    validate_cached(key, obj["data"])
                    return obj
            except (OSError, ValueError, WeatherError):
                pass
        return None

    def write(self, key, obj):
        if not self.directory:
            return
        tmp = None
        try:
            self.directory.mkdir(parents=True, exist_ok=True)
            with tempfile.NamedTemporaryFile(
                mode="w", encoding="utf-8", dir=self.directory, delete=False
            ) as f:
                tmp = f.name
                json.dump(
                    obj, f, ensure_ascii=False, separators=(",", ":"), allow_nan=False
                )
            os.replace(tmp, self.path(key))
        except (OSError, ValueError):
            pass
        finally:
            if tmp and os.path.exists(tmp):
                try:
                    os.unlink(tmp)
                except OSError:
                    pass

    def get(self, key, fetch, ttl, stale_limit=0, daily=False):
        obj = self.read(key)
        now = time.time()
        age = now - obj["fetched_at"] if obj else float("inf")
        usable = obj is not None and age >= 0
        if usable and daily:
            data = obj["data"]
            try:
                usable = data.get("date") == local_day(data.get("timezone"), now)
                if usable and data.get("time") is not None:
                    validate_current_time(data["time"], data["timezone"])
            except WeatherError:
                usable = False
        if usable and age < ttl and not self.refresh:
            state = "cached"
        else:
            try:
                data = fetch()
                obj = {"version": 1, "fetched_at": time.time(), "data": data}
                self.write(key, obj)
                state = "live"
            except WeatherError as e:
                if not usable or age > stale_limit:
                    raise
                return {
                    **obj["data"],
                    "fetched_at": utc_time(obj["fetched_at"]),
                    "cache_state": "stale",
                    "error": str(e),
                }
        return {
            **obj["data"],
            "fetched_at": utc_time(obj["fetched_at"]),
            "cache_state": state,
        }


def utc_time(timestamp):
    return datetime.fromtimestamp(timestamp, UTC).isoformat(timespec="seconds")


def parse_profile(path):
    """Read city/region from secretary/profile.md. Returns (city, region)."""
    city, region = "", ""
    try:
        with open(path, encoding="utf-8") as f:
            text = f.read()
    except (OSError, UnicodeError):
        return city, region
    m = re.search(r"^city[ \t]*:[ \t]*([^\r\n]*)$", text, re.MULTILINE | re.IGNORECASE)
    if m:
        city = m.group(1).strip().strip("\"' ")
    m = re.search(
        r"^region[ \t]*:[ \t]*([^\r\n]*)$", text, re.MULTILINE | re.IGNORECASE
    )
    if m:
        region = m.group(1).strip().strip("\"' ").lower()
    return city, region


def find_profile(explicit):
    from .runtime_files import secretary_path

    return str(
        Path(explicit).expanduser().resolve()
        if explicit
        else secretary_path() / "profile.md"
    )


def build_advice(temp_c, rain, snow=False, rain_from=None):
    umbrella = f"umbrella for after {rain_from}" if rain_from else "take umbrella"
    bits = (
        [umbrella] if rain else (["rain forecast unavailable"] if rain is None else [])
    )
    if snow:
        bits.append("snow, wear boots")
    elif rain and temp_c is not None and temp_c < 10:
        bits.append("wet and cold, rain boots help")
    if temp_c is None:
        pass
    elif temp_c < 5:
        bits.append("cold, wear winter coat")
    elif temp_c < 15:
        bits.append("cool, bring a jacket")
    elif temp_c > 28:
        bits.append("hot, stay cool")
    return "; ".join(bits) + "." if bits else ""


def aqi_level(us_aqi):
    if us_aqi is None:
        return "unknown"
    if us_aqi <= 50:
        return "good"
    if us_aqi <= 100:
        return "moderate"
    if us_aqi <= 150:
        return "unhealthy for sensitive groups"
    if us_aqi <= 200:
        return "unhealthy"
    if us_aqi <= 300:
        return "very unhealthy"
    return "hazardous"


def aqi_advice(us_aqi):
    if us_aqi is None:
        return ""
    if us_aqi <= 50:
        return ""
    if us_aqi <= 100:
        return "sensitive people reduce prolonged outdoor exertion."
    if us_aqi <= 150:
        return "sensitive groups limit outdoor time."
    if us_aqi <= 200:
        return "limit outdoor exertion."
    return "avoid outdoor exertion."


def _geocode_languages(city):
    """Order geocoding languages so native-script names are found.

    Open-Meteo matches the query against names in the requested language:
    ``上海`` with ``language=en`` returns no results, while ``language=zh``
    finds it (and ``Москва`` needs ``ru``). English queries work in both,
    so trying ``en`` first preserves current behaviour and a ``zh`` fallback
    fixes Chinese-character cities like Shanghai.
    """
    if re.search(r"[\u4e00-\u9fff\uf900-\ufaff]", city):
        return ["zh", "en"]
    if re.search(r"[\u0400-\u04ff]", city):
        return ["ru", "en", "zh"]
    if re.search(r"[\u3040-\u30ff]", city):
        return ["ja", "zh", "en"]
    if re.search(r"[\uac00-\ud7af]", city):
        return ["ko", "zh", "en"]
    return ["en", "zh"]


def openmeteo_geocode(city, timeout=TIMEOUT):
    parts = [part.strip() for part in city.split(",")]
    if not parts[0] or any(not part for part in parts):
        raise PlaceError("city must have nonempty location components")
    saw_filtered_empty = False
    saw_ambiguous = False
    for lang in _geocode_languages(city):
        q = urllib.parse.urlencode(
            {"name": parts[0], "count": 10, "language": lang, "format": "json"}
        )
        data = http_get_json(
            "https://geocoding-api.open-meteo.com/v1/search?" + q, timeout=timeout
        )
        res = (data or {}).get("results") or []
        if not res:
            continue
        try:
            if not isinstance(res, list) or not all(
                isinstance(item, dict) for item in res
            ):
                raise WeatherError("invalid geocoding response")
            if len(parts) > 1:
                country = parts[-1].casefold()
                res = [
                    item
                    for item in res
                    if country
                    in (
                        str(item.get("country_code", "")).casefold(),
                        str(item.get("country", "")).casefold(),
                    )
                ]
                for region in parts[1:-1]:
                    res = [
                        item
                        for item in res
                        if region.casefold()
                        in (
                            str(item.get("admin1", "")).casefold(),
                            str(item.get("admin2", "")).casefold(),
                        )
                    ]
            exact = [
                item
                for item in res
                if str(item.get("name", "")).casefold() == parts[0].casefold()
            ]
            if exact:
                res = exact
            if not res:
                saw_filtered_empty = True
                continue
            if (
                len({(item.get("latitude"), item.get("longitude")) for item in res})
                != 1
            ):
                saw_ambiguous = True
                continue
            location = res[0]
            if not isinstance(location.get("name", city), str):
                raise WeatherError("invalid geocoding name")
            lat, lon = number(location["latitude"]), number(location["longitude"])
            validate_coordinates(lat, lon)
            out = {
                "latitude": lat,
                "longitude": lon,
                "city": location.get("name", city),
                "country": location.get("country_code"),
                "admin1": location.get("admin1"),
            }
            if isinstance(location.get("timezone"), str) and location["timezone"]:
                out["timezone"] = location["timezone"]
            return out
        except (KeyError, TypeError, IndexError, AttributeError):
            raise WeatherError("invalid geocoding response") from None
    if saw_ambiguous:
        raise PlaceError(
            "city is ambiguous; specify country/region or verified coordinates"
        )
    if saw_filtered_empty:
        raise PlaceError(
            "no city matches the confirmed country/region; use verified coordinates"
        )
    if re.search(r"[^\x00-\x7f]", city):
        raise PlaceError(
            "city not found; try English/Pinyin like 'Shanghai, CN' or use --lat/--lon"
        )
    raise PlaceError("city not found; use a qualified city or --lat/--lon")


def fetch_openmeteo(city, lat, lon, timeout=TIMEOUT):
    q = urllib.parse.urlencode(
        {
            "latitude": lat,
            "longitude": lon,
            "current": "temperature_2m,weather_code",
            "hourly": "temperature_2m,precipitation_probability",
            "daily": "temperature_2m_max,temperature_2m_min,precipitation_probability_max,weather_code,rain_sum,showers_sum,snowfall_sum,sunrise,sunset",
            "timezone": "auto",
            "forecast_days": 2,
        }
    )
    d = http_get_json("https://api.open-meteo.com/v1/forecast?" + q, timeout=timeout)
    cur, daily = d.get("current", {}), d.get("daily", {})
    if not isinstance(cur, dict) or not isinstance(daily, dict) or not cur.get("time"):
        raise WeatherError("missing weather data")

    def first(key):
        values = daily.get(key)
        if values is None or values == []:
            return None
        if not isinstance(values, list):
            raise WeatherError("invalid daily weather data")
        return values[0] if key == "time" else number(values[0])

    day, zone = first("time"), d.get("timezone")
    if day != local_day(zone):
        raise WeatherError("forecast is not for today")
    validate_current_time(cur["time"], zone)
    code, day_code = number(cur.get("weather_code")), first("weather_code")
    temp = number(cur.get("temperature_2m"))
    tmax, tmin = first("temperature_2m_max"), first("temperature_2m_min")
    prob = first("precipitation_probability_max")
    rain_sum, showers, snow_sum = (
        first("rain_sum"),
        first("showers_sum"),
        first("snowfall_sum"),
    )
    if (prob is not None and not 0 <= prob <= 100) or any(
        v is not None and v < 0 for v in (rain_sum, showers, snow_sum)
    ):
        raise WeatherError("invalid precipitation data")
    snow = day_code in SNOW_WMO or (snow_sum or 0) > 0
    column = lambda key: daily.get(key) if isinstance(daily.get(key), list) else []
    # Each forecast day's [code, snow, low, high, rain chance], so a later day keeps its range without hourly data.
    days = {}
    for index, when in enumerate(column("time")):
        wmo, fall, low, high, chance = (
            number(values[index]) if index < len(values) else None
            for values in map(
                column,
                (
                    "weather_code",
                    "snowfall_sum",
                    "temperature_2m_min",
                    "temperature_2m_max",
                    "precipitation_probability_max",
                ),
            )
        )
        days[when] = [wmo, wmo in SNOW_WMO or (fall or 0) > 0, low, high, chance]
    # The daily code reflects the worst hour, even trace drizzle; a low probability overrides it.
    signal = day_code in RAIN_WMO or (rain_sum or 0) + (showers or 0) > 0.2
    rain = (
        signal
        and (prob is None or prob >= RAIN_SIGNAL_MIN_PROB)
        or (prob is not None and prob >= 50 and not snow)
    )
    if not rain and all(v is None for v in (day_code, prob, rain_sum, showers)):
        rain = None
    text = WMO_TEXT.get(code, "unknown")
    return {
        "city": city,
        "date": day,
        "timezone": zone,
        "time": cur["time"],
        "temp_c": temp,
        "temp_min_c": tmin,
        "temp_max_c": tmax,
        "rain": "unknown" if rain is None else ("yes" if rain else "no"),
        "snow": snow,
        "days": days,
        "precip_prob_pct": prob,
        "condition": text,
        "daily_condition": WMO_TEXT.get(day_code, "unknown"),
        "advice": build_advice(temp, rain, snow=snow),
        "provider": "open-meteo",
        "aqi": None,
        "hourly": hourly_series(
            d.get("hourly"),
            {"temp": "temperature_2m", "prob": "precipitation_probability"},
        ),
        "sun": [
            [rise, sunset]
            for rise, sunset in zip(
                daily.get("sunrise") or [], daily.get("sunset") or []
            )
            if isinstance(rise, str) and isinstance(sunset, str)
        ],
    }


def hourly_series(hourly, fields):
    """Hourly values keyed by local ISO hour; None when the provider omitted or broke them."""
    if not isinstance(hourly, dict) or not isinstance(hourly.get("time"), list):
        return None
    series = {"time": hourly["time"]}
    for name, key in fields.items():
        values = hourly.get(key)
        if not isinstance(values, list) or len(values) != len(series["time"]):
            return None
        series[name] = [number(value) for value in values]
    return series if all(isinstance(t, str) for t in series["time"]) else None


def fetch_aqi_openmeteo(lat, lon, timeout=TIMEOUT):
    q = urllib.parse.urlencode(
        {
            "latitude": lat,
            "longitude": lon,
            "current": "us_aqi,european_aqi,pm2_5,ozone",
            "hourly": "us_aqi",
            "timezone": "auto",
            "forecast_days": 2,
        }
    )
    d = http_get_json(
        "https://air-quality-api.open-meteo.com/v1/air-quality?" + q, timeout=timeout
    )
    cur = d.get("current")
    if not isinstance(cur, dict) or not isinstance(cur.get("time"), str):
        raise WeatherError("missing AQI data")
    us = number(cur.get("us_aqi"))
    if us is None or us < 0:
        raise WeatherError("AQI unavailable")
    if cur["time"][:10] != local_day(d.get("timezone")):
        raise WeatherError("AQI is not for today")
    validate_current_time(cur["time"], d["timezone"])
    return {
        "time": cur["time"],
        "date": cur["time"][:10],
        "timezone": d.get("timezone"),
        "us_aqi": us,
        "eu_aqi": number(cur.get("european_aqi")),
        "pm25": number(cur.get("pm2_5")),
        "o3": number(cur.get("ozone")),
        "pollutant_unit": "ug/m3",
        "level": aqi_level(us),
        "source": "open-meteo/cams-model",
        "hourly": hourly_series(d.get("hourly"), {"us_aqi": "us_aqi"}),
    }


def fetch_aqi_waqi(city=None, lat=None, lon=None, token="", timeout=TIMEOUT):
    if lat is not None and lon is not None:
        url = f"https://api.waqi.info/feed/geo:{lat};{lon}/?" + urllib.parse.urlencode(
            {"token": token}
        )
    else:
        url = (
            f"https://api.waqi.info/feed/{urllib.parse.quote(city, safe='')}/?"
            + urllib.parse.urlencode({"token": token})
        )
    d = http_get_json(url, timeout=timeout)
    if d.get("status") != "ok":
        raise WeatherError("WAQI lookup failed (check token and station coverage)")
    data = d["data"]
    if not isinstance(data, dict):
        raise WeatherError("invalid WAQI data")
    iaqi = data.get("iaqi", {})
    us = data.get("aqi")
    try:
        us = int(us) if us not in (None, "-", "") else None
    except (ValueError, TypeError, OverflowError):
        us = None
    if us is None or us < 0:
        raise WeatherError("station AQI unavailable")
    observed = (data.get("time") or {}).get("iso")
    try:
        stamp = datetime.fromisoformat(observed)
        if (
            stamp.tzinfo is None
            or not -3600 <= time.time() - stamp.timestamp() <= STALE_LIMIT
        ):
            raise ValueError
    except (ValueError, TypeError):
        raise WeatherError(
            "station observation missing or older than 6 hours"
        ) from None
    return {
        "time": observed,
        "us_aqi": us,
        "pm25_subindex": number((iaqi.get("pm25") or {}).get("v")),
        "o3_subindex": number((iaqi.get("o3") or {}).get("v")),
        "dominant": data.get("dominentpol"),
        "station": (data.get("city") or {}).get("name"),
        "url": (data.get("city") or {}).get("url"),
        "attributions": [
            {"name": str(a.get("name", "")), "url": str(a.get("url", ""))}
            for a in (data.get("attributions") or [])
            if isinstance(a, dict)
        ],
        "level": aqi_level(us),
        "source": "waqi-station",
    }


def fetch_aqi_goodair(lat, lon, timezone="Asia/Shanghai", timeout=TIMEOUT):
    q = urllib.parse.urlencode({"lat": lat, "lon": lon})
    d = http_get_json(f"https://goodairapp.com/api/v1/near?{q}", timeout=timeout)
    if not d.get("found"):
        raise WeatherError("no nearby air quality monitoring station")
    dist = number(d.get("distance_km"))
    if dist is not None and dist > STATION_MAX_DISTANCE_KM:
        raise WeatherError("nearest air quality station is too far away")
    us = number(d.get("us_aqi"))
    if us is None or us < 0:
        raise WeatherError("station AQI unavailable")
    measured = d.get("measured_at")
    try:
        if not isinstance(measured, str) or not measured:
            raise ValueError
        stamp = datetime.fromisoformat(measured.replace("Z", "+00:00"))
        if (
            stamp.tzinfo is None
            or not -3600 <= time.time() - stamp.timestamp() <= STALE_LIMIT
        ):
            raise ValueError
    except (ValueError, TypeError):
        raise WeatherError(
            "station observation missing or older than 6 hours"
        ) from None
    try:
        zone = ZoneInfo(timezone)
    except (ZoneInfoNotFoundError, ValueError, TypeError):
        zone = UTC
        timezone = "UTC"
    local_stamp = stamp.astimezone(zone)
    cn = None
    if d.get("scale") == "China AQI":
        raw_cn = number(d.get("aqi"))
        if raw_cn is not None and raw_cn >= 0:
            cn = round(raw_cn)
    city_name = d.get("city") if isinstance(d.get("city"), str) else ""
    region_name = d.get("region") if isinstance(d.get("region"), str) else ""
    station_label = ", ".join(part for part in (city_name, region_name) if part) or None
    stations = d.get("stations")
    stations = int(stations) if type(stations) is int and stations > 0 else None
    url = d.get("url")
    if not isinstance(url, str) or not url.startswith("https://goodairapp.com/"):
        url = "https://goodairapp.com/"
    attribution = (
        "Good Air (official CNEMC monitoring stations)"
        if cn is not None
        else "Good Air (official monitoring stations)"
    )
    out = {
        "date": local_stamp.date().isoformat(),
        "timezone": timezone,
        "time": local_stamp.isoformat(timespec="seconds"),
        "us_aqi": round(us),
        "dominant": d.get("main_pollutant")
        if isinstance(d.get("main_pollutant"), str)
        else None,
        "stations": stations,
        "station": station_label,
        "distance_km": round(dist, 1) if dist is not None else None,
        "url": url,
        "attributions": [{"name": attribution, "url": url}],
        "level": aqi_level(us),
        "source": "goodair-station",
    }
    if cn is not None:
        out["china_aqi"] = cn
    return out


def fetch_cma_stations(timeout=TIMEOUT):
    d = http_get_json(
        "https://weather.cma.cn/api/map/weather/1?t=1",
        headers=CMA_HEADERS,
        timeout=timeout,
        max_bytes=CMA_STATIONS_MAX_BYTES,
    )
    rows = ((d.get("data") or {}).get("city")) if d.get("code") == 0 else None
    if not isinstance(rows, list) or not rows:
        raise WeatherError("CMA station directory unavailable")
    stations = []
    for row in rows:
        if not isinstance(row, list) or len(row) < 6:
            continue
        sid, name = row[0], row[1]
        try:
            lat, lon = float(row[4]), float(row[5])
        except (TypeError, ValueError):
            continue
        if (
            isinstance(sid, str)
            and sid
            and isinstance(name, str)
            and math.isfinite(lat)
            and math.isfinite(lon)
            and -90 <= lat <= 90
            and -180 <= lon <= 180
        ):
            stations.append([sid, name, lat, lon])
    if not stations:
        raise WeatherError("CMA station directory empty")
    return {"stations": stations}


def nearest_cma_station(stations, lat, lon):
    best, best_dist = None, float("inf")
    for row in stations:
        if not isinstance(row, list) or len(row) < 4:
            continue
        dist = haversine_km(lat, lon, row[2], row[3])
        if dist < best_dist:
            best, best_dist = row, dist
    if best is None or best_dist > STATION_MAX_DISTANCE_KM:
        raise WeatherError("no nearby CMA weather station")
    return best[0], best[1], best_dist


def _cma_temp(value):
    val = number(value)
    if val is None or not (-100 <= val <= 70):
        return None
    return val


def fetch_cma_weather(station_id, timeout=TIMEOUT):
    q = urllib.parse.urlencode({"stationid": station_id})
    d = http_get_json(
        f"https://weather.cma.cn/api/weather/view?{q}",
        headers=CMA_HEADERS,
        timeout=timeout,
    )
    data = d.get("data") if d.get("code") == 0 else None
    if not isinstance(data, dict):
        raise WeatherError("CMA weather lookup failed")
    loc = data.get("location") or {}
    now = data.get("now") or {}
    daily_raw = data.get("daily")
    last_update = data.get("lastUpdate")
    if (
        not isinstance(now, dict)
        or not isinstance(daily_raw, list)
        or not daily_raw
        or not isinstance(last_update, str)
    ):
        raise WeatherError("missing CMA weather data")
    try:
        obs_dt = datetime.strptime(last_update.strip(), "%Y/%m/%d %H:%M")
    except ValueError:
        raise WeatherError("invalid CMA observation timestamp") from None
    obs_iso = obs_dt.strftime("%Y-%m-%dT%H:%M")
    zone = "Asia/Shanghai"
    validate_current_time(obs_iso, zone)
    temp = _cma_temp(now.get("temperature"))
    if temp is None:
        raise WeatherError("CMA temperature unavailable")
    humidity = number(now.get("humidity"))
    if humidity is not None and not (0 <= humidity <= 100):
        humidity = None
    precip_now = number(now.get("precipitation"))
    if precip_now is not None and (precip_now < 0 or precip_now >= 9000):
        precip_now = None
    daily = []
    for item in daily_raw:
        if not isinstance(item, dict) or not isinstance(item.get("date"), str):
            continue
        try:
            day_iso = (
                datetime.strptime(item["date"].strip(), "%Y/%m/%d").date().isoformat()
            )
        except ValueError:
            continue
        low, high = _cma_temp(item.get("low")), _cma_temp(item.get("high"))
        if low is None or high is None:
            continue
        day_code = item.get("dayCode")
        night_code = item.get("nightCode")
        day_wmo = CMA_WMO.get(day_code) if type(day_code) is int else None
        night_wmo = CMA_WMO.get(night_code) if type(night_code) is int else None
        codes = [c for c in (day_wmo, night_wmo) if c is not None]
        storm = any(c in STORM_WMO for c in codes)
        snow = any(c in SNOW_WMO for c in codes)
        rain = any(c in RAIN_WMO for c in codes)
        wmo = (
            next((c for c in codes if c in STORM_WMO), None)
            or next((c for c in codes if c in SNOW_WMO), None)
            or next((c for c in codes if c in RAIN_WMO), None)
            or (day_wmo if day_wmo is not None else night_wmo)
        )
        daily.append(
            {
                "date": day_iso,
                "low": low,
                "high": high,
                "day_wmo": day_wmo,
                "night_wmo": night_wmo,
                "wmo": wmo,
                "day_text": str(item.get("dayText") or ""),
                "night_text": str(item.get("nightText") or ""),
                "rain": rain,
                "snow": snow,
                "storm": storm,
            }
        )
    if not daily or daily[0]["date"] != local_day(zone):
        raise WeatherError("CMA forecast is not for today")
    alarms = []
    for item in data.get("alarm") or []:
        if not isinstance(item, dict):
            continue
        title = str(item.get("title") or "").strip()
        if not title:
            continue
        alarms.append(
            {
                "title": title,
                "signal": str(item.get("signaltype") or "").strip() or None,
                "level": str(item.get("signallevel") or "").strip() or None,
                "severity": str(item.get("severity") or "").strip() or None,
                "effective": str(item.get("effective") or "").strip() or None,
            }
        )
    return {
        "station_id": str(loc.get("id") or station_id),
        "station_name": str(loc.get("name") or station_id),
        "station_path": str(loc.get("path") or "") or None,
        "url": f"https://weather.cma.cn/web/weather/{urllib.parse.quote(str(loc.get('id') or station_id), safe='')}.html",
        "date": daily[0]["date"],
        "timezone": zone,
        "time": obs_iso,
        "temp_c": temp,
        "humidity_pct": humidity,
        "precip_now_mm": precip_now,
        "daily": daily,
        "alarms": alarms,
    }


def _cma_local_time(cma, target_zone):
    """Convert CMA's Asia/Shanghai observation timestamp into target_zone."""
    cma_zone_name = cma.get("timezone") or "Asia/Shanghai"
    try:
        src_zone = ZoneInfo(cma_zone_name)
        dst_zone = ZoneInfo(target_zone or cma_zone_name)
        obs = datetime.fromisoformat(cma["time"])
        if obs.tzinfo is None:
            obs = obs.replace(tzinfo=src_zone)
        local_obs = obs.astimezone(dst_zone)
        return local_obs.strftime("%Y-%m-%dT%H:%M"), local_obs.hour
    except (ValueError, TypeError, ZoneInfoNotFoundError):
        raw = str(cma.get("time") or "")
        return raw, int(raw[11:13]) if len(raw) >= 13 and raw[11:13].isdigit() else 12


def apply_cma(out, cma, distance_km=None):
    """Enrich a mainland-China weather read with official CMA station observations and daily forecasts."""
    target_zone = out.get("timezone") or cma.get("timezone") or "Asia/Shanghai"
    observed_at, hour = _cma_local_time(cma, target_zone)
    today = next(
        (entry for entry in cma["daily"] if entry["date"] == out.get("date")),
        cma["daily"][0],
    )
    has_hourly = bool(out.get("hourly"))
    out["temp_c"] = cma["temp_c"]
    if not out.get("time"):
        out["time"] = observed_at
    out["temp_min_c"] = today["low"]
    out["temp_max_c"] = today["high"]
    if cma.get("humidity_pct") is not None:
        out["humidity_pct"] = cma["humidity_pct"]
    if not has_hourly:
        out["snow"] = today["snow"]
    out["rain"] = "yes" if (today["rain"] and not out.get("snow")) else "no"
    out["daily_condition"] = WMO_TEXT.get(today["wmo"], "unknown")
    current_wmo = (
        today["wmo"]
        if (cma.get("precip_now_mm") or 0) > 0
        else (
            today["day_wmo"]
            if 6 <= hour < 18 and today["day_wmo"] is not None
            else today["night_wmo"]
            if today["night_wmo"] is not None
            else today["wmo"]
        )
    )
    out["condition"] = WMO_TEXT.get(current_wmo, out.get("condition") or "unknown")
    out["provider"] = "cma+open-meteo" if has_hourly else "cma"
    station = {
        "id": cma["station_id"],
        "name": cma["station_name"],
        "path": cma.get("station_path"),
        "distance_km": round(distance_km, 1) if distance_km is not None else None,
        "url": cma["url"],
        "observed_at": observed_at,
    }
    if cma.get("cache_state"):
        station["cache_state"] = cma["cache_state"]
    out["station"] = station
    out["cma_forecast"] = {
        "low": today["low"],
        "high": today["high"],
        "day_text": today["day_text"],
        "night_text": today["night_text"],
        "rain": today["rain"],
        "snow": today["snow"],
    }
    out["alarms"] = list(cma.get("alarms") or [])
    days = dict(out.get("days") or {})
    for entry in cma["daily"]:
        if has_hourly and entry["date"] in days:
            continue
        existing = days.get(entry["date"])
        existing_prob = (
            existing[4] if isinstance(existing, list) and len(existing) > 4 else None
        )
        days[entry["date"]] = [
            entry["wmo"],
            entry["snow"],
            entry["low"],
            entry["high"],
            existing_prob,
        ]
    out["days"] = days
    out["advice"] = build_advice(out["temp_c"], out["rain"] == "yes", snow=out["snow"])


def cma_weather_dict(cma, city, lat, lon, location=None, distance_km=None):
    """Build a standalone normalized weather dict from CMA when Open-Meteo fails."""
    loc_tz = (location or {}).get("timezone")
    tz = cma.get("timezone") or "Asia/Shanghai"
    if isinstance(loc_tz, str) and loc_tz:
        try:
            ZoneInfo(loc_tz)
            tz = loc_tz
        except (ZoneInfoNotFoundError, ValueError):
            pass
    observed_at, _ = _cma_local_time(cma, tz)
    out = {
        "city": city,
        "latitude": lat,
        "longitude": lon,
        "date": observed_at[:10] if len(observed_at) >= 10 else cma["date"],
        "timezone": tz,
        "time": None,
        "provider": "cma",
        "cache_state": cma.get("cache_state", "live"),
        "fetched_at": cma.get("fetched_at"),
        "aqi": None,
        "hourly": None,
    }
    if location and location.get("country"):
        out["country"] = location["country"]
        out["admin1"] = location.get("admin1")
    apply_cma(out, cma, distance_km)
    return out


def validate_coordinates(lat, lon):
    if (
        lat is None
        or lon is None
        or not math.isfinite(lat)
        or not math.isfinite(lon)
        or not (-90 <= lat <= 90 and -180 <= lon <= 180)
    ):
        raise WeatherError("provide both --lat (-90..90) and --lon (-180..180)")


def forecast_frame(out, aqi, now=None, day=None):
    """The 18 hours a briefing charts: 06:00–24:00, or 18:00 to noon for late briefings.

    A later `day` (ISO date) always covers its 06:00–24:00.

    `past` counts frame hours already gone when the briefing was made; summaries
    use only the hours after it. None when the provider sent no usable hours.
    """
    hourly = out.get("hourly")
    if not hourly:
        return None
    zone = ZoneInfo(out["timezone"])
    now = datetime.fromtimestamp(time.time() if now is None else now, zone)
    if day:
        start = datetime.fromisoformat(day).replace(hour=6, tzinfo=zone)
    else:
        start = now.replace(
            hour=18 if now.hour >= 18 else 6, minute=0, second=0, microsecond=0
        )
    # Prefer continuous provider-local wall-clock hours (which Open-Meteo returns with one
    # fixed offset across DST nights); fall back to UTC-stepped local hours when a provider
    # omits a spring-forward nonexistent hour such as 02:00.
    stamps = [
        (start + timedelta(hours=index)).strftime("%Y-%m-%dT%H:%M")
        for index in range(FRAME_HOURS)
    ]
    rows = dict(zip(hourly["time"], zip(hourly["temp"], hourly["prob"])))
    used_utc_stamps = False
    if not all(stamp in rows for stamp in stamps):
        utc_start = start.astimezone(UTC)
        utc_stamps = [
            (utc_start + timedelta(hours=index))
            .astimezone(zone)
            .strftime("%Y-%m-%dT%H:%M")
            for index in range(FRAME_HOURS)
        ]
        if utc_stamps != stamps and all(stamp in rows for stamp in utc_stamps):
            stamps = utc_stamps
            used_utc_stamps = True
        else:
            return None
    temps, probs = zip(*(rows[stamp] for stamp in stamps))
    if None in temps or None in probs:
        return None
    air = [None] * FRAME_HOURS
    is_station = (aqi or {}).get("source") in STATION_AQI_SOURCES
    air_now = None
    if is_station and not day and (aqi or {}).get("us_aqi") is not None:
        air_now = {"us": round(aqi["us_aqi"])}
        if aqi.get("china_aqi") is not None:
            air_now["cn"] = round(aqi["china_aqi"])
    else:
        series = (aqi or {}).get("hourly") or ((aqi or {}).get("model") or {}).get(
            "hourly"
        )
        if series:
            values = dict(zip(series["time"], series["us_aqi"]))
            # Air is all or nothing; a missing hour leaves the weather frame without it.
            if all(values.get(stamp) is not None for stamp in stamps):
                air = [values[stamp] for stamp in stamps]
    offset = lambda stamp: (
        (
            datetime.fromisoformat(stamp).replace(tzinfo=zone).astimezone(UTC)
            - start.astimezone(UTC)
        ).total_seconds()
        / 3600
        if used_utc_stamps
        else (
            datetime.fromisoformat(stamp).replace(tzinfo=zone) - start
        ).total_seconds()
        / 3600
    )
    sun, light = [], []
    for rise, sunset in out.get("sun") or []:
        rise, sunset = offset(rise), offset(sunset)
        light.append((rise, sunset))
        sun += [["sunrise", round(at, 2)] for at in (rise,) if 0 <= at < FRAME_HOURS]
        sun += [["sunset", round(at, 2)] for at in (sunset,) if 0 <= at < FRAME_HOURS]
    night, cursor = [], 0
    for rise, sunset in sorted(light):
        if rise > cursor and cursor < FRAME_HOURS:
            night.append([round(cursor, 2), round(min(rise, FRAME_HOURS), 2)])
        cursor = max(cursor, sunset)
    if light and cursor < FRAME_HOURS:
        night.append([round(cursor, 2), FRAME_HOURS])
    lat, lon = out["latitude"], out["longitude"]
    station = (aqi or {}).get("url") if is_station else None
    result = {
        "start": start.strftime("%Y-%m-%dT%H:%M"),
        "past": min(
            max(int((now - start).total_seconds() // 3600), 0), FRAME_HOURS - 1
        ),
        "hours": [
            [round(t, 1), round(p), None if a is None else round(a)]
            for t, p, a in zip(temps, probs, air)
        ],
        "sun": sorted(sun, key=lambda entry: entry[1]),
        "night": [span for span in night if span[1] > span[0]],
        "snow": (out.get("days") or {}).get(day, [None, False])[1]
        if day
        else bool(out.get("snow")),
        "links": {
            "forecast": "https://open-meteo.com/en/docs?"
            + urllib.parse.urlencode(
                {
                    "latitude": lat,
                    "longitude": lon,
                    "hourly": "temperature_2m,precipitation_probability",
                    "timezone": "auto",
                    "forecast_days": 2,
                }
            )
            + "#api_response",
            "air": station
            if isinstance(station, str) and station.startswith("https://")
            else "https://open-meteo.com/en/docs/air-quality-api?"
            + urllib.parse.urlencode(
                {
                    "latitude": lat,
                    "longitude": lon,
                    "hourly": "us_aqi",
                    "timezone": "auto",
                    "forecast_days": 2,
                }
            )
            + "#api_response",
        },
    }
    if air_now is not None:
        result["air_now"] = air_now
    return result


def frame_ahead(frame):
    """The hours after the briefing: high/low, rain peak and when it starts or eases."""
    first = datetime.fromisoformat(frame["start"]).hour
    clock = lambda index: (
        "24:00"
        if first + index == 24 and index == FRAME_HOURS
        else f"{(first + index) % 24:02d}:00"
    )
    rows = frame["hours"][frame["past"] :]
    wet = [prob >= WET_HOUR_PROB for _, prob, _ in rows]
    first_wet = wet.index(True) if any(wet) else None
    return {
        "from": clock(frame["past"]),
        "until": clock(FRAME_HOURS),
        "temp_min_c": min(t for t, _, _ in rows),
        "temp_max_c": max(t for t, _, _ in rows),
        "rain_peak_pct": max(prob for _, prob, _ in rows),
        "rain_from": None if first_wet is None else clock(frame["past"] + first_wet),
        "rain_until": (
            None
            if not wet[0]
            else clock(frame["past"] + wet.index(False))
            if False in wet
            else clock(FRAME_HOURS)
        ),
    }


def apply_frame(out, frame):
    """Judge rain and advice from the hours ahead, not hours that already passed."""
    ahead = frame_ahead(frame)
    wet_ahead = ahead["rain_from"] is not None
    snow = bool(out.get("snow")) and wet_ahead
    rain = wet_ahead and not snow
    later = (
        ahead["rain_from"]
        if ahead["rain_from"] is not None and ahead["rain_from"] != ahead["from"]
        else None
    )
    out.update(
        frame=frame,
        ahead=ahead,
        rain="yes" if rain else "no",
        precip_prob_pct=ahead["rain_peak_pct"],
        advice=build_advice(out["temp_c"], rain, snow=snow, rain_from=later),
    )
    # The current code can show model drizzle in an hour the frame calls dry; the hours ahead are the one precipitation source.
    if ahead["rain_from"] != ahead["from"] and out["condition"] in PRECIP_TEXT:
        out["condition"] = None
    stamp_frame(out, frame)


def stamp_frame(out, frame):
    """The page shows when each source's figures were current; a stale copy says it could not refresh."""
    air = out.get("aqi") if (out.get("aqi") or {}).get("us_aqi") is not None else None
    frame["as_of"] = {
        "forecast": [out["time"][11:16], out.get("cache_state") == "stale"],
        "air": air and [air["time"][11:16], air.get("cache_state") == "stale"],
    }


def outlook(out, frame, day):
    """The evening card for a later day: [outlook, low, high, icon, sky, compare, alert, bring], decided by code.

    Without the day's hours (frame None) it keeps the daily range and says only whether rain or snow is likely,
    or that rain is unknown when the day has neither a rain chance nor a weather code.
    """
    clock = lambda index: f"{6 + index:02d}:00"
    code, snow, low, high, chance = (out.get("days") or {}).get(day) or [None] * 5
    kind = "snow" if snow else "rain"
    if frame:
        temps = [t for t, _, _ in frame["hours"]]
        low, high = round(min(temps)), round(max(temps))
        wet = [p >= WET_HOUR_PROB for _, p, _ in frame["hours"]] + [False]
        spans = [
            (i, wet.index(False, i))
            for i in range(FRAME_HOURS)
            if wet[i] and (i == 0 or not wet[i - 1])
        ]
    elif None in (low, high):
        raise WeatherError(f"no forecast for {day}")
    else:
        low, high = round(low), round(high)
        # The day's highest hourly chance; with none, its worst-hour code.
        wet = (
            chance >= WET_HOUR_PROB
            if chance is not None
            else code in RAIN_WMO | SNOW_WMO
        )
        spans = [(0, 0)] if wet else []
    if not frame and chance is None and code is None:
        sky = ["unknown"]
    elif not spans:
        sky = ["dry"]
    elif not frame:
        sky = ["likely", kind]
    elif len(spans) > 1:
        sky = ["on-off", kind, clock(spans[0][0])]
    elif spans[0] == (0, FRAME_HOURS):
        sky = ["all", kind]
    elif spans[0][0] == 0:
        sky = ["until", kind, clock(spans[0][1])]
    elif spans[0][1] == FRAME_HOURS:
        sky = ["from", kind, clock(spans[0][0])]
    else:
        sky = ["between", kind, clock(spans[0][0]), clock(spans[0][1])]
    compare = None
    hourly, before = (
        out.get("hourly"),
        (date.fromisoformat(day) - timedelta(days=1)).isoformat(),
    )
    if frame and hourly and before + "T06:00" in hourly["time"]:
        today = hourly["temp"][hourly["time"].index(before + "T06:00") :][:FRAME_HOURS]
        today = max(today) if len(today) == FRAME_HOURS and None not in today else None
        change = today is not None and max(temps) - today
    else:
        today = ((out.get("days") or {}).get(before) or [None] * 5)[3]
        change = today is not None and high - round(today)
    if change and abs(change) >= 3:
        compare = ("much-" if abs(change) >= 6 else "") + (
            "warmer" if change > 0 else "cooler"
        )
    # Like a rain code, a storm code with no likely-wet hour is not a storm worth a heads-up.
    alert = (
        "storm"
        if code in STORM_WMO and spans
        else "snow"
        if snow
        else "ice"
        if low <= 0
        else "heat"
        if high >= 30
        else None
    )
    symbol = (
        "storm"
        if alert == "storm"
        else "snow"
        if snow and spans
        else "rain"
        if spans
        else "sun"
        if code in (0, 1)
        else "partly"
        if code == 2
        else "cloud"
    )
    bring = [[next(item for limit, item in CLOTHING if high < limit)]]
    if high - low >= 8:
        bring.append(["layers"])
    if snow:
        bring.append(["boots"])
    elif spans:
        bring.append(["umbrella-after", sky[2]] if sky[0] == "from" else ["umbrella"])
        if high < 10:
            bring.append(["waterproof-shoes"])
    return ["outlook", low, high, symbol, sky, compare, alert, bring]


def outlook_text(card, say=lambda words, **values: words.format(**values)):
    """The card's phrases; `say` translates them for the page."""
    _, _, _, _, sky, compare, alert, bring = card[:8]
    shape = SKY_TEXT[sky[0]] if len(sky) == 1 else SKY_TEXT[sky[0]][sky[1]]
    times = (
        dict(zip(("start", "end"), sky[2:]))
        if sky[0] == "between"
        else {"time": sky[2]}
        if len(sky) > 2
        else {}
    )
    return {
        "sky": say(shape, **times),
        "compare": compare and say(COMPARE_TEXT[compare]),
        "alert": alert and say(ALERT_TEXT[alert]),
        "bring": [
            say(BRING_TEXT[item[0]], **({"time": item[1]} if len(item) > 1 else {}))
            for item in bring
        ],
    }


def brief(out):
    def fmt(value):
        return "?" if value is None else f"{value:g}"

    stale = " STALE" if out["cache_state"] == "stale" else ""
    cma_station = (
        out.get("station") if str(out.get("provider", "")).startswith("cma") else None
    )
    if out.get("outlook"):
        card, words = out["outlook"], outlook_text(out["outlook"])
        facts = [words["sky"]] + [
            words[key] for key in ("compare", "alert") if words[key]
        ]
        tomorrow_tag = (
            f"[CMA · {cma_station['name']}]"
            if cma_station and not out.get("frame")
            else "[Open-Meteo]"
        )
        lines = [
            f"{out['city']} tomorrow ({out['day']}, "
            + ("06:00–24:00 " if out.get("frame") else "")
            + f"{out['timezone']}){stale}: {card[1]}..{card[2]}C"
            + ("" if out.get("frame") else " (daily range; no hourly forecast)")
            + ". "
            + ". ".join(fact.rstrip(".") for fact in facts)
            + ". Get ready tonight: "
            + ", ".join(words["bring"]).lower()
            + ". "
            + tomorrow_tag
        ]
        if out.get("warnings"):
            lines.append("Warning: " + "; ".join(out["warnings"]))
        return "\n".join(lines)
    probability = out.get("precip_prob_pct")
    rain = out["rain"] + (
        f" ({fmt(probability)}% precip)" if probability is not None else ""
    )
    line = (
        f"{out['city']} {out['date']} {out['time'][11:16]} {out['timezone']}{stale}: "
        f"{out['condition']}, {fmt(out['temp_c'])}C "
        f"({fmt(out['temp_min_c'])}..{fmt(out['temp_max_c'])}C); rain {rain}."
    )
    ahead = out.get("ahead")
    if ahead:
        # Precipitation now belongs with the rain clause; beside the temperature, writers copy it onto the temperature card.
        precip = out["condition"] in PRECIP_TEXT
        sky = "" if precip or not out["condition"] else out["condition"] + ", "
        if ahead["rain_from"] is None:
            wet = "dry"
        elif ahead["rain_from"] == ahead["from"]:
            wet = (
                "rain likely now"
                + (f", {out['condition']}" if precip else "")
                + (
                    f", easing by {ahead['rain_until']}"
                    if ahead["rain_until"] != ahead["until"]
                    else ""
                )
            )
        else:
            wet = f"dry until {ahead['rain_from']}, then rain likely"
        line = (
            f"{out['city']} {out['date']} {out['time'][11:16]} {out['timezone']}{stale}: "
            f"{sky}{fmt(out['temp_c'])}C; {ahead['from']}–{ahead['until']}: "
            f"{fmt(ahead['temp_min_c'])}..{fmt(ahead['temp_max_c'])}C, {wet} "
            f"(rain chance up to {fmt(ahead['rain_peak_pct'])}%)."
        )
    if out["advice"]:
        line += " " + out["advice"]
    provider_tag = (
        f"[CMA · {cma_station['name']} / Open-Meteo]"
        if cma_station and out.get("ahead")
        else f"[CMA · {cma_station['name']}]"
        if cma_station
        else "[Open-Meteo]"
    )
    lines = [line + " " + provider_tag]
    for alarm in out.get("alarms") or []:
        if isinstance(alarm, dict) and alarm.get("title"):
            lines.append("Alert: " + alarm["title"])
    aqi = out.get("aqi")
    if aqi and aqi.get("us_aqi") is not None:
        is_model = aqi["source"] == "open-meteo/cams-model"
        is_goodair = aqi["source"] == "goodair-station"
        source = (
            "Open-Meteo/CAMS model"
            if is_model
            else "Good Air / CNEMC station"
            if is_goodair and aqi.get("china_aqi") is not None
            else "Good Air station"
            if is_goodair
            else "WAQI station"
        )
        stamp = aqi["time"][11:16] if (is_model or is_goodair) else aqi["time"]
        cn_note = (
            f" (China AQI {fmt(aqi['china_aqi'])})"
            if aqi.get("china_aqi") is not None
            else ""
        )
        line = (
            f"AQI US {fmt(aqi['us_aqi'])} {aqi['level']}{cn_note} [{source}; {stamp}]"
        )
        if aqi.get("cache_state") == "stale":
            line += " STALE"
        station = aqi.get("station") if is_model else aqi
        if isinstance(station, dict) and station.get("us_aqi") is not None:
            agencies = ", ".join(
                str(a.get("name", ""))
                for a in station.get("attributions", [])
                if isinstance(a, dict)
            )
            station_desc = station.get("station") or "nearby"
            if station.get("stations"):
                station_desc += f", {station['stations']} stations"
            label = f"{station_desc}; {agencies}" if agencies else station_desc
            if is_model:
                line += f"; WAQI station {fmt(station['us_aqi'])} {station['level']} ({label}; {station['time']})"
            else:
                line += f" ({label})"
        advice = aqi_advice(aqi["us_aqi"])
        if advice:
            line += ". " + advice
        lines.append(line)
    elif out["aqi_source"] != "off":
        lines.append("AQI unavailable.")
    if out.get("warnings"):
        lines.append("Warning: " + "; ".join(out["warnings"]))
    return "\n".join(lines)


def widget(runtime):
    """The phone widgets' forecast: the account's own city and cache, read the way the briefing reads it."""
    try:
        out = read(arguments(["--secretary-dir", str(runtime), "--timeout", "5"]))
    except WeatherError:
        out = {}
    if not out.get("frame"):
        return {"error": "Forecast unavailable"}
    return {"city": out["city"], "frame": out["frame"]}


def arguments(argv=None):
    ap = argparse.ArgumentParser(
        description="GoodMorning weather + AQI fetch (free sources only)"
    )
    ap.add_argument("--city", default="")
    ap.add_argument("--region", choices=["global", "mainland-china"], default="")
    ap.add_argument("--lat", type=float, default=None)
    ap.add_argument("--lon", type=float, default=None)
    ap.add_argument("--profile", default="")
    ap.add_argument(
        "--secretary-dir",
        help="Selected runtime; uses its profile.md and cache unless explicitly overridden",
    )
    ap.add_argument(
        "--aqi-source",
        choices=["auto", "open-meteo", "waqi", "goodair", "off"],
        default="auto",
    )
    ap.add_argument("--json", action="store_true")
    ap.add_argument(
        "--day",
        type=lambda value: date.fromisoformat(value).isoformat(),
        help="The evening card for 06:00–24:00 of a later local day (YYYY-MM-DD); no air quality",
    )
    from .runtime_files import cache_path

    ap.add_argument("--cache-dir")
    ap.add_argument(
        "--refresh",
        action="store_true",
        help="Fetch again; retain bounded stale fallback",
    )
    ap.add_argument("--no-cache", action="store_true", help="No disk reads or writes")
    ap.add_argument(
        "--timeout",
        type=float,
        default=TIMEOUT,
        help="Timeout per HTTP attempt in seconds (default: 8)",
    )
    a = ap.parse_args(argv)

    if a.secretary_dir:
        from .runtime_files import secretary_path

        runtime = secretary_path(a.secretary_dir)
        a.profile = a.profile or str(runtime / "profile.md")
        a.cache_dir = a.cache_dir or str(runtime / "cache")
    a.cache_dir = a.cache_dir or str(cache_path())
    return a


def read(a):
    """The weather, AQI and forecast frame for parsed arguments; raises WeatherError when weather is unavailable."""
    from .runtime_files import cache_path

    prof_city, prof_region = parse_profile(find_profile(a.profile or None))
    using_profile_location = (
        a.lat is None
        and a.lon is None
        and not a.city
        and not os.environ.get("GM_CITY")
        and not os.environ.get("CITY")
    )
    city = a.city or os.environ.get("GM_CITY") or os.environ.get("CITY") or prof_city
    region = a.region or (prof_region if using_profile_location else "")
    force_global = a.region == "global"
    waqi_tok = os.environ.get("WAQI_TOKEN") or os.environ.get("WAQI_API_TOKEN", "")
    if not math.isfinite(a.timeout) or a.timeout <= 0:
        raise WeatherError("--timeout must be a positive finite number")
    if a.aqi_source == "waqi" and not waqi_tok:
        raise WeatherError(
            "WAQI_TOKEN missing; get a free token at https://aqicn.org/data-platform/token/"
        )
    cache = Cache(
        None if a.no_cache else cache_path(a.cache_dir) / "weather", a.refresh
    )
    location = {}
    if a.lat is not None or a.lon is not None:
        validate_coordinates(a.lat, a.lon)
        lat, lon = a.lat, a.lon
        city = a.city or f"{lat:g},{lon:g}"
    else:
        if not city:
            raise WeatherError(
                "no city; pass --city, set GM_CITY, or set city in secretary/profile.md"
            )
        location = cache.get(
            "geocode:v2:" + city.casefold().strip(),
            lambda: openmeteo_geocode(city, a.timeout),
            GEOCODE_TTL,
            stale_limit=365 * 86400,
        )
        lat, lon, city = location["latitude"], location["longitude"], location["city"]
    key = f"{lat},{lon}"
    china = (
        False if force_global else is_mainland_china(region, location.get("country"))
    )

    def fetch_cma_for_coords():
        directory = cache.get(
            "cma-stations:v1",
            lambda: fetch_cma_stations(a.timeout),
            GEOCODE_TTL,
            stale_limit=365 * 86400,
        )
        sid, _, dist = nearest_cma_station(directory["stations"], lat, lon)
        cma_data = cache.get(
            "cma:v1:" + sid,
            lambda: fetch_cma_weather(sid, a.timeout),
            WEATHER_TTL,
            STALE_LIMIT,
            daily=True,
        )
        return cma_data, dist

    def fetch_goodair_cached(tz):
        return cache.get(
            "aqi:goodair:" + key,
            lambda: fetch_aqi_goodair(lat, lon, timezone=tz, timeout=a.timeout),
            AQI_TTL,
            STALE_LIMIT,
            daily=True,
        )

    def fetch_model_cached():
        return cache.get(
            "aqi:" + key,
            lambda: fetch_aqi_openmeteo(lat, lon, a.timeout),
            AQI_TTL,
            STALE_LIMIT,
            daily=True,
        )

    jobs = {
        "weather": lambda: cache.get(
            "weather:v3:" + key,
            lambda: fetch_openmeteo(city, lat, lon, a.timeout),
            WEATHER_TTL,
            STALE_LIMIT,
            daily=True,
        )
    }
    if china:
        jobs["cma"] = fetch_cma_for_coords
    if a.aqi_source == "open-meteo" or (a.aqi_source == "auto" and not china):
        # The model forecast covers tomorrow too, so the evening card charts it; station readings are live only.
        jobs["model"] = fetch_model_cached
    if (a.aqi_source == "goodair" or (a.aqi_source == "auto" and china)) and not a.day:
        jobs["goodair"] = lambda: fetch_goodair_cached("Asia/Shanghai")
    if waqi_tok and a.aqi_source in ("auto", "waqi") and not a.day:
        # WAQI forbids redistribution of cached/archive data. Keep station data live-only.
        jobs["station"] = lambda: fetch_aqi_waqi(
            lat=lat, lon=lon, token=waqi_tok, timeout=a.timeout
        )

    def run_jobs(batch):
        batch_results, batch_warnings = {}, []
        with ThreadPoolExecutor(max_workers=len(batch)) as pool:
            futures = {name: pool.submit(fetch) for name, fetch in batch.items()}
            for name, future in futures.items():
                try:
                    batch_results[name] = future.result()
                except (
                    WeatherError,
                    KeyError,
                    TypeError,
                    ValueError,
                    AttributeError,
                ) as e:
                    message = (
                        str(e)
                        if isinstance(e, WeatherError)
                        else "invalid provider response"
                    )
                    source_name = {
                        "weather": "open-meteo",
                        "station": "waqi-station",
                        "goodair": "goodair-station",
                        "cma": "cma",
                    }.get(name, "open-meteo/cams-model")
                    batch_results[name] = {"error": message, "source": source_name}
                    batch_warnings.append(name + ": " + message)
        return batch_results, batch_warnings

    results, warnings = run_jobs(jobs)
    weather_failed = "temp_c" not in results["weather"]
    cma_entry = results.get("cma")
    if (
        weather_failed
        and not isinstance(cma_entry, tuple)
        and not china
        and not force_global
        and not location.get("country")
        and 18 <= lat <= 54
        and 73 <= lon <= 135
    ):
        fb_cma_results, _ = run_jobs({"cma": fetch_cma_for_coords})
        if isinstance(fb_cma_results.get("cma"), tuple):
            china = True
            cma_entry = fb_cma_results["cma"]
            results["cma"] = cma_entry
            if a.aqi_source == "auto" and not a.day:
                extra_results, extra_warnings = run_jobs(
                    {"goodair": lambda: fetch_goodair_cached("Asia/Shanghai")}
                )
                results.update(extra_results)
                warnings.extend(extra_warnings)
            elif a.aqi_source == "auto" and a.day:
                results.pop("model", None)
                warnings = [
                    w_msg for w_msg in warnings if not w_msg.startswith("model: ")
                ]
    if weather_failed:
        if not isinstance(cma_entry, tuple):
            raise WeatherError("weather unavailable: " + results["weather"]["error"])
        cma_data, cma_dist = cma_entry
        out = cma_weather_dict(cma_data, city, lat, lon, location, cma_dist)
        if cma_data.get("cache_state") == "stale":
            warnings.append(
                "cma: using stale same-day data (" + cma_data["error"] + ")"
            )
    else:
        out = results["weather"]
        out["city"] = city  # Labels are not part of the coordinate-keyed cache.
        out["latitude"], out["longitude"] = lat, lon
        if location.get("country"):
            out["country"], out["admin1"] = location["country"], location.get("admin1")

        # Coordinates in mainland China passed without --city/--region are detected via Open-Meteo's timezone.
        if (
            not force_global
            and not china
            and is_mainland_china(timezone=out.get("timezone"))
        ):
            china = True
            late_jobs = {"cma": fetch_cma_for_coords}
            if a.aqi_source == "auto" and not a.day:
                late_jobs["goodair"] = lambda: fetch_goodair_cached(
                    out.get("timezone") or "Asia/Shanghai"
                )
            extra_results, extra_warnings = run_jobs(late_jobs)
            results.update(extra_results)
            warnings.extend(extra_warnings)
            if a.aqi_source == "auto" and a.day:
                results.pop("model", None)
                warnings = [
                    w_msg for w_msg in warnings if not w_msg.startswith("model: ")
                ]

        cma_entry = results.get("cma")
        if isinstance(cma_entry, tuple):
            cma_data, cma_dist = cma_entry
            apply_cma(out, cma_data, cma_dist)
            if cma_data.get("cache_state") == "stale":
                warnings.append(
                    "cma: using stale same-day data (" + cma_data["error"] + ")"
                )

    # For mainland China in auto mode, fall back to Open-Meteo/CAMS only if every ground-station source failed.
    if china and a.aqi_source == "auto" and not a.day:
        has_station = any(
            isinstance(results.get(k), dict) and results[k].get("us_aqi") is not None
            for k in ("station", "goodair")
        )
        if not has_station and "model" not in results:
            fb_results, fb_warnings = run_jobs({"model": fetch_model_cached})
            results.update(fb_results)
            warnings.extend(fb_warnings)

    for name in ("weather", "model", "goodair"):
        if (
            isinstance(results.get(name), dict)
            and results[name].get("cache_state") == "stale"
        ):
            warnings.append(
                name + ": using stale same-day data (" + results[name]["error"] + ")"
            )
    if location.get("cache_state") == "stale":
        warnings.append("geocode: using saved coordinates")

    model, waqi, goodair = (
        results.get("model"),
        results.get("station"),
        results.get("goodair"),
    )
    if a.aqi_source == "goodair":
        aqi = goodair
    elif a.aqi_source == "waqi":
        aqi = waqi
    elif a.aqi_source == "open-meteo":
        aqi = model
    elif china:
        if a.day:
            aqi = None
        # Mainland China: prefer live ground-station observations (WAQI > Good Air / CNEMC) over CAMS global model.
        elif waqi and waqi.get("us_aqi") is not None:
            aqi = {**waqi}
            if goodair:
                aqi["goodair"] = goodair
        elif goodair and goodair.get("us_aqi") is not None:
            aqi = {**goodair}
            if waqi:
                aqi["station"] = waqi
        elif model and model.get("us_aqi") is not None:
            aqi = {**model}
            if waqi:
                aqi["station"] = waqi
            if goodair:
                aqi["goodair"] = goodair
        else:
            aqi = waqi or goodair or model
    else:
        if model and model.get("us_aqi") is not None:
            aqi = {**model}
            if waqi:
                aqi["station"] = waqi
        elif waqi and waqi.get("us_aqi") is not None:
            aqi = {**waqi}
            if model:
                aqi["model"] = model
        else:
            aqi = model or waqi
    if (
        isinstance(aqi, dict)
        and aqi.get("source") == "goodair-station"
        and out.get("timezone")
        and aqi.get("timezone") != out["timezone"]
        and isinstance(aqi.get("time"), str)
    ):
        try:
            local_stamp = datetime.fromisoformat(aqi["time"]).astimezone(
                ZoneInfo(out["timezone"])
            )
            aqi = {
                **aqi,
                "timezone": out["timezone"],
                "date": local_stamp.date().isoformat(),
                "time": local_stamp.isoformat(timespec="seconds"),
            }
        except (ValueError, ZoneInfoNotFoundError):
            pass
    out.update(aqi=aqi, aqi_source=a.aqi_source, warnings=warnings)
    if a.day:
        frame = forecast_frame(out, aqi, day=a.day)
        if frame:
            stamp_frame(out, frame)
        # Today's condition, rain and advice would contradict tomorrow's card. The frame is for the page's chart only.
        keep = (
            "city",
            "country",
            "admin1",
            "latitude",
            "longitude",
            "timezone",
            "provider",
            "station",
            "cache_state",
            "fetched_at",
            "warnings",
        )
        return {
            **{key: out[key] for key in keep if key in out},
            "day": a.day,
            "outlook": outlook(out, frame, a.day),
            **({"frame": frame} if frame else {}),
        }
    frame = forecast_frame(out, aqi)
    if frame:
        apply_frame(out, frame)
    out.pop("hourly", None)
    for value in (aqi, (aqi or {}).get("model")):
        if isinstance(value, dict):
            value.pop("hourly", None)
    return out


def main(argv=None):
    a = arguments(argv)
    try:
        out = read(a)
        print(
            json.dumps(out, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
            if a.json
            else brief(out)
        )
        return 0
    except WeatherError as e:
        if a.json:
            print(json.dumps({"error": str(e)}, separators=(",", ":")))
        else:
            print("error: " + str(e), file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
