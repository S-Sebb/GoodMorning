"""Account location search, validation, weather-cache warming, and atomic profile persistence."""

import time
import urllib.parse
from datetime import UTC, datetime
from functools import lru_cache
from pathlib import Path
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError, available_timezones

from goodmorning import weather
from goodmorning.runtime_files import cache_path, profile_fields, set_profile_fields

MAX_QUERY_LENGTH = 120
MAX_CITY_LENGTH = 120
MAX_RESULTS = 8
REGIONS = ("global", "mainland-china")

INVALID_MESSAGE = "Choose a location from the search results."
UNINITIALIZED_MESSAGE = "Initialize your profile before changing your location."
SEARCH_UNAVAILABLE_MESSAGE = "Location search is temporarily unavailable. Try again."

# Common country names and abbreviations users type after a comma (e.g. "London, UK", "上海, 中国").
COUNTRY_ALIASES = {
    "uk": "gb",
    "u.k.": "gb",
    "great britain": "gb",
    "britain": "gb",
    "england": "gb",
    "scotland": "gb",
    "wales": "gb",
    "northern ireland": "gb",
    "英国": "gb",
    "usa": "us",
    "u.s.": "us",
    "u.s.a.": "us",
    "united states": "us",
    "united states of america": "us",
    "america": "us",
    "美国": "us",
    "china": "cn",
    "prc": "cn",
    "p.r.c.": "cn",
    "中国": "cn",
    "中国大陆": "cn",
    "canada": "ca",
    "加拿大": "ca",
    "australia": "au",
    "澳大利亚": "au",
    "澳洲": "au",
    "japan": "jp",
    "日本": "jp",
    "south korea": "kr",
    "korea": "kr",
    "韩国": "kr",
    "singapore": "sg",
    "新加坡": "sg",
    "hong kong": "hk",
    "香港": "hk",
    "taiwan": "tw",
    "台湾": "tw",
    "macau": "mo",
    "macao": "mo",
    "澳门": "mo",
    "germany": "de",
    "德国": "de",
    "france": "fr",
    "法国": "fr",
    "netherlands": "nl",
    "荷兰": "nl",
    "switzerland": "ch",
    "瑞士": "ch",
    "new zealand": "nz",
    "新西兰": "nz",
    "india": "in",
    "印度": "in",
    "thailand": "th",
    "泰国": "th",
    "uae": "ae",
    "阿联酋": "ae",
    "brazil": "br",
    "巴西": "br",
}


@lru_cache(maxsize=1)
def _available_timezones():
    return frozenset(available_timezones())


def _has_control(text):
    return any(ord(ch) < 32 or ord(ch) == 127 for ch in text)


def validate_timezone(value):
    """Accept canonical IANA time zones (normalizing Etc/UTC to UTC)."""
    if not isinstance(value, str) or not value or value != value.strip():
        raise ValueError(INVALID_MESSAGE)
    if _has_control(value) or ".." in value:
        raise ValueError(INVALID_MESSAGE)
    canonical = "UTC" if value == "Etc/UTC" else value
    if canonical not in _available_timezones():
        raise ValueError(INVALID_MESSAGE)
    try:
        ZoneInfo(canonical)
    except (ZoneInfoNotFoundError, ValueError):
        raise ValueError(INVALID_MESSAGE) from None
    return canonical


def format_offset(zone_name, now=None):
    """Format the current DST-aware UTC offset (e.g. 'UTC+08:00', 'UTC−05:00')."""
    if not isinstance(zone_name, str) or not zone_name.strip():
        return ""
    try:
        zone = ZoneInfo(zone_name)
    except (ZoneInfoNotFoundError, ValueError):
        return ""
    instant = now if now is not None else datetime.now(UTC)
    delta = instant.astimezone(zone).utcoffset()
    minutes = int(delta.total_seconds() // 60) if delta is not None else 0
    sign = "+" if minutes >= 0 else "−"
    hours, mins = divmod(abs(minutes), 60)
    return f"UTC{sign}{hours:02d}:{mins:02d}"


def derive_region(country_code="", timezone="", region=""):
    """Determine weather/AQI routing region: mainland-china for CN, global elsewhere."""
    cc = str(country_code or "").strip().upper()
    if cc:
        return "mainland-china" if cc == "CN" else "global"
    cleaned = str(region or "").strip().casefold()
    if cleaned in REGIONS:
        return cleaned
    if str(timezone or "").strip() in ("Asia/Shanghai", "Asia/Urumqi"):
        return "mainland-china"
    return "global"


REDUNDANT_ADMIN_SUFFIXES = (
    "municipality",
    "city",
    "metropolis",
    "prefecture",
    "province",
    "state",
    "region",
    "shi",
    "sar",
    "special administrative region",
)


def _is_redundant_admin1(name, admin1, *, include_cjk=True):
    n = (name or "").strip().casefold()
    a = (admin1 or "").strip().casefold()
    if not n or not a:
        return True
    if a == n:
        return True
    if a.startswith(n + " ") and a[len(n) + 1 :] in REDUNDANT_ADMIN_SUFFIXES:
        return True
    if include_cjk and a.startswith(n) and a[len(n) :] in ("市", "省", "特别行政区"):
        return True
    return False


def format_city(name, admin1="", country_code=""):
    """Canonical `city` stored in profile.md (e.g. 'Edinburgh, Scotland, GB', 'Shanghai, CN', or 'Tokyo, JP')."""
    parts = [name.strip()]
    a1 = (admin1 or "").strip()
    cc = (country_code or "").strip().upper()
    if a1 and not _is_redundant_admin1(parts[0], a1, include_cjk=False):
        parts.append(a1)
    if cc:
        parts.append(cc)
    return ", ".join(part for part in parts if part)


def format_label(name, admin1="", country=""):
    """Human-friendly candidate label for the search dropdown."""
    parts = [name.strip()]
    a1 = (admin1 or "").strip()
    if a1 and not _is_redundant_admin1(parts[0], a1, include_cjk=True):
        parts.append(a1)
    c = (country or "").strip()
    if c and all(c.casefold() != existing.casefold() for existing in parts):
        parts.append(c)
    return ", ".join(part for part in parts if part)


def _matches_qualifier(item, raw_part):
    folded = raw_part.casefold()
    alias = COUNTRY_ALIASES.get(folded)
    fields = [
        str(item.get("country_code") or "").casefold(),
        str(item.get("country") or "").casefold(),
        str(item.get("admin1") or "").casefold(),
        str(item.get("admin2") or "").casefold(),
    ]
    if folded in fields:
        return True
    if alias and alias == fields[0]:
        return True
    return False


def _normalize_candidate(item, now):
    if not isinstance(item, dict):
        return None
    name = str(item.get("name") or "").strip()
    if not name or _has_control(name):
        return None
    lat = weather.number(item.get("latitude"))
    lon = weather.number(item.get("longitude"))
    try:
        weather.validate_coordinates(lat, lon)
        tz = validate_timezone(item.get("timezone"))
    except (weather.WeatherError, ValueError):
        return None
    country_code = str(item.get("country_code") or "").strip().upper()
    if country_code and (
        len(country_code) != 2
        or not country_code.isascii()
        or not country_code.isalpha()
    ):
        country_code = ""
    admin1 = str(item.get("admin1") or "").strip()
    if _has_control(admin1):
        admin1 = ""
    country = str(item.get("country") or "").strip()
    if _has_control(country):
        country = ""
    city = format_city(name, admin1, country_code)
    if not city or len(city) > MAX_CITY_LENGTH:
        return None
    population = weather.number(item.get("population")) or 0
    return {
        "city": city,
        "label": format_label(name, admin1, country or country_code),
        "name": name,
        "admin1": admin1,
        "country": country or country_code,
        "country_code": country_code,
        "region": derive_region(country_code, tz),
        "timezone": tz,
        "offset": format_offset(tz, now),
        "latitude": lat,
        "longitude": lon,
        "population": int(population) if population > 0 else 0,
    }


def _query_openmeteo(name, lang, timeout, fetcher):
    q = urllib.parse.urlencode(
        {"name": name, "count": 10, "language": lang, "format": "json"}
    )
    data = fetcher(
        "https://geocoding-api.open-meteo.com/v1/search?" + q, timeout=timeout
    )
    res = (data or {}).get("results") or []
    return res if isinstance(res, list) else []


def search_locations(query, timeout=weather.TIMEOUT, now=None, fetcher=None):
    """Search candidate cities via Open-Meteo geocoding, supporting English and non-Latin queries."""
    if not isinstance(query, str):
        raise ValueError("Enter a city name to search.")
    cleaned = query.strip()
    if not cleaned or len(cleaned) > MAX_QUERY_LENGTH or _has_control(cleaned):
        raise ValueError("Enter a city name to search.")
    fetch = fetcher or weather.http_get_json
    parts = [part.strip() for part in cleaned.split(",") if part.strip()]
    if not parts:
        raise ValueError("Enter a city name to search.")

    attempts = [(parts[0], parts[1:])]
    # Also support space-separated trailing country hints such as "London UK" when comma-free search returns nothing.
    if len(parts) == 1 and " " in parts[0]:
        head, tail = parts[0].rsplit(" ", 1)
        if head.strip() and (
            tail.casefold() in COUNTRY_ALIASES
            or (len(tail) == 2 and tail.isascii() and tail.isalpha())
        ):
            attempts.append((head.strip(), [tail.strip()]))

    langs = weather._geocode_languages(cleaned)
    last_error = None
    for search_name, qualifiers in attempts:
        for lang in langs:
            try:
                raw_results = _query_openmeteo(search_name, lang, timeout, fetch)
            except weather.WeatherError as error:
                last_error = error
                continue
            if not raw_results:
                continue
            filtered = raw_results
            for qualifier in qualifiers:
                filtered = [
                    item for item in filtered if _matches_qualifier(item, qualifier)
                ]
            candidates = []
            seen = set()
            for item in filtered:
                entry = _normalize_candidate(item, now)
                if not entry:
                    continue
                dedup_key = (entry["city"].casefold(), entry["timezone"])
                if dedup_key in seen:
                    continue
                seen.add(dedup_key)
                candidates.append(entry)
                if len(candidates) >= MAX_RESULTS:
                    break
            if candidates:
                return candidates
    if last_error is not None:
        raise weather.WeatherError(SEARCH_UNAVAILABLE_MESSAGE) from last_error
    return []


def resolve_location(query, timeout=weather.TIMEOUT, now=None, fetcher=None):
    """Resolve a free-text location query to a single unambiguous candidate."""
    candidates = search_locations(query, timeout=timeout, now=now, fetcher=fetcher)
    if not candidates:
        raise ValueError(
            "location_not_found: No matching city was found. Try adding the country or province/state, "
            "such as 'London, GB' or 'Hangzhou, Zhejiang, CN'."
        )
    if len(candidates) == 1:
        return candidates[0]
    parts = [part.strip() for part in query.split(",") if part.strip()]
    primary = parts[0].casefold() if parts else ""
    exact = [entry for entry in candidates if entry["name"].casefold() == primary]
    if exact:
        candidates = exact
    if len(candidates) == 1:
        return candidates[0]
    top = candidates[0]
    rest = candidates[1:]
    # Allow a clearly dominant city over unpopulated/tiny hamlets (e.g. "Tokyo" or "Shanghai, CN").
    if top["population"] > 0 and all(
        other["population"] == 0
        or (len(parts) > 1 and other["population"] * 100 < top["population"])
        for other in rest
    ):
        return top
    choices = "; ".join(entry["city"] for entry in candidates[:4])
    raise ValueError(
        f"ambiguous_location: Multiple places match '{query.strip()}'. Specify one such as: {choices}"
    )


def _warm_geocode_cache(runtime, entry):
    """Store exact picked coordinates in the weather cache so weather and widgets match at once."""
    lat = entry.get("latitude")
    lon = entry.get("longitude")
    if lat is None or lon is None:
        return
    try:
        weather.validate_coordinates(lat, lon)
    except weather.WeatherError:
        return
    key = "geocode:v2:" + entry["city"].casefold().strip()
    data = {
        "latitude": lat,
        "longitude": lon,
        "city": entry.get("name") or entry["city"].split(",", 1)[0].strip(),
        "country": entry.get("country_code") or None,
        "admin1": entry.get("admin1") or None,
        "timezone": entry["timezone"],
    }
    weather.Cache(cache_path(runtime) / "weather").write(
        key, {"version": 1, "fetched_at": time.time(), "data": data}
    )


def read_location(runtime, now=None):
    """Return (initialized, location_dict) from profile.md without creating a profile."""
    profile_path = Path(runtime) / "profile.md"
    if profile_path.is_symlink():
        raise ValueError("Unsafe profile")
    if not profile_path.is_file():
        return False, None
    fields = profile_fields(runtime)
    city = (fields.get("city") or "").strip()
    tz = (fields.get("timezone") or "").strip()
    if not city and not tz:
        return False, None
    region = derive_region(region=fields.get("region", ""), timezone=tz)
    return True, {
        "city": city,
        "region": region,
        "timezone": tz,
        "offset": format_offset(tz, now),
    }


def write_location(runtime, value, now=None, fetcher=None):
    """Validate and atomically save `city`, `region`, and `timezone` in an existing profile.md."""
    profile_path = Path(runtime) / "profile.md"
    if profile_path.is_symlink():
        raise ValueError("Unsafe profile")
    if not profile_path.is_file():
        raise ValueError(UNINITIALIZED_MESSAGE)

    if isinstance(value, str):
        resolved = resolve_location(value, now=now, fetcher=fetcher)
    elif isinstance(value, dict):
        city = value.get("city")
        if not isinstance(city, str):
            raise ValueError(INVALID_MESSAGE)
        city = city.strip()
        if not city or len(city) > MAX_CITY_LENGTH or _has_control(city):
            raise ValueError(INVALID_MESSAGE)
        tz = validate_timezone(value.get("timezone"))
        cc = str(value.get("country_code") or "").strip().upper()
        if cc and (len(cc) != 2 or not cc.isascii() or not cc.isalpha()):
            raise ValueError(INVALID_MESSAGE)
        raw_region = str(value.get("region") or "").strip().casefold()
        if raw_region and raw_region not in REGIONS:
            raise ValueError(INVALID_MESSAGE)
        region = derive_region(country_code=cc, timezone=tz, region=raw_region)
        lat = value.get("latitude")
        lon = value.get("longitude")
        if lat is not None or lon is not None:
            lat = weather.number(lat)
            lon = weather.number(lon)
            try:
                weather.validate_coordinates(lat, lon)
            except weather.WeatherError:
                raise ValueError(INVALID_MESSAGE) from None
        name = str(value.get("name") or "").strip()
        admin1 = str(value.get("admin1") or "").strip()
        if _has_control(name) or _has_control(admin1):
            raise ValueError(INVALID_MESSAGE)
        resolved = {
            "city": city,
            "region": region,
            "timezone": tz,
            "country_code": cc,
            "name": name,
            "admin1": admin1,
            "latitude": lat,
            "longitude": lon,
        }
    else:
        raise ValueError(INVALID_MESSAGE)

    saved = set_profile_fields(
        runtime,
        {
            "city": resolved["city"],
            "region": resolved["region"],
            "timezone": resolved["timezone"],
        },
    )
    _warm_geocode_cache(runtime, {**resolved, **saved})
    return {
        "city": saved["city"],
        "region": saved["region"],
        "timezone": saved["timezone"],
        "offset": format_offset(saved["timezone"], now),
    }
