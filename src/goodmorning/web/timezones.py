"""Canonical IANA time zone validation, listing and account persistence."""

from datetime import UTC, datetime
from functools import lru_cache
from pathlib import Path
from zoneinfo import TZPATH, ZoneInfo, ZoneInfoNotFoundError, available_timezones

from goodmorning.runtime_files import profile_fields, set_profile_fields

# Standard IANA geographic regions shown in the Account pop-up selector.
AREAS = (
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
)

# Frequently used global zones offered first under "Common time zones".
COMMON = (
    "UTC",
    "Pacific/Honolulu",
    "America/Los_Angeles",
    "America/Denver",
    "America/Chicago",
    "America/New_York",
    "America/Toronto",
    "America/Sao_Paulo",
    "Europe/London",
    "Europe/Paris",
    "Europe/Berlin",
    "Europe/Amsterdam",
    "Europe/Zurich",
    "Asia/Dubai",
    "Asia/Kolkata",
    "Asia/Bangkok",
    "Asia/Singapore",
    "Asia/Hong_Kong",
    "Asia/Shanghai",
    "Asia/Taipei",
    "Asia/Seoul",
    "Asia/Tokyo",
    "Australia/Sydney",
    "Pacific/Auckland",
)

INVALID_MESSAGE = "Choose a time zone from the list."


@lru_cache(maxsize=1)
def _available():
    return frozenset(available_timezones())


@lru_cache(maxsize=1)
def _zoneinfo_cache():
    """Cached ZoneInfo instances for the canonical dropdown zones (zone.tab when available)."""
    avail = _available()
    listed = set()
    for root in TZPATH:
        tab = Path(root) / "zone.tab"
        if tab.is_file():
            for line in tab.read_text(encoding="utf-8", errors="ignore").splitlines():
                if not line or line.startswith("#"):
                    continue
                parts = line.split("\t")
                if len(parts) >= 3:
                    name = parts[2].strip()
                    if name in avail and name.split("/", 1)[0] in AREAS:
                        listed.add(name)
            if listed:
                break
    if not listed:
        listed = {name for name in avail if name.split("/", 1)[0] in AREAS}
    for name in COMMON:
        if name in avail:
            listed.add(name)
    result = {}
    for name in sorted(listed):
        try:
            result[name] = ZoneInfo(name)
        except (ZoneInfoNotFoundError, ValueError):
            continue
    return result


def validate_timezone(value):
    """Accept canonical dropdown IANA zones (normalizing Etc/UTC to UTC); reject aliases and invalid values."""
    if not isinstance(value, str) or not value or value != value.strip():
        raise ValueError(INVALID_MESSAGE)
    if any(ord(ch) < 32 or ord(ch) == 127 for ch in value) or ".." in value:
        raise ValueError(INVALID_MESSAGE)
    canonical = "UTC" if value == "Etc/UTC" else value
    if canonical not in _zoneinfo_cache():
        raise ValueError(INVALID_MESSAGE)
    return canonical


def format_offset(minutes):
    sign = "+" if minutes >= 0 else "−"
    total = abs(minutes)
    hours, mins = divmod(total, 60)
    return f"UTC{sign}{hours:02d}:{mins:02d}"


def format_label(name, *, current_only=False):
    """Human-friendly place label for the dropdown; `<option value>` keeps the exact IANA ID."""
    if name == "UTC":
        return "UTC"
    if current_only:
        return name.replace("_", " ").replace("/", " / ")
    area, sep, rest = name.partition("/")
    if sep and area in AREAS:
        return rest.replace("_", " ").replace("/", " / ")
    return name.replace("_", " ").replace("/", " / ")


def zone_entry(name, zone_obj, instant, *, current_only=False):
    if zone_obj is not None:
        offset_delta = instant.astimezone(zone_obj).utcoffset()
        minutes = (
            int(offset_delta.total_seconds() // 60) if offset_delta is not None else 0
        )
        offset = format_offset(minutes)
    else:
        minutes = 0
        offset = ""
    if current_only:
        group = "Current"
    elif name == "UTC":
        group = "UTC"
    else:
        area, sep, _ = name.partition("/")
        group = area if sep and area in AREAS else "Current"
    return {
        "id": name,
        "group": group,
        "label": format_label(name, current_only=current_only),
        "offset": offset,
        "minutes": minutes,
    }


def _existing_zoneinfo(name):
    """Resolve an already-saved legacy/alias ZoneInfo safely, or return None if unavailable on this host."""
    if (
        not isinstance(name, str)
        or not name
        or name != name.strip()
        or ".." in name
        or any(ord(ch) < 32 or ord(ch) == 127 for ch in name)
        or name not in _available()
    ):
        return None
    try:
        return ZoneInfo(name)
    except (ZoneInfoNotFoundError, ValueError):
        return None


def list_zones(current=None, now=None):
    """Dropdown entries with current UTC offsets, sorted by (offset, id) within each group."""
    instant = now if now is not None else datetime.now(UTC)
    cache = _zoneinfo_cache()
    entries = [zone_entry(name, zi, instant) for name, zi in cache.items()]
    if isinstance(current, str) and current.strip() and current not in cache:
        # Always include an already-saved legacy, alias, or unresolvable zone so the user can see it and switch away.
        existing = _existing_zoneinfo(current)
        entries.append(zone_entry(current, existing, instant, current_only=True))
    entries.sort(key=lambda item: (item["minutes"], item["id"]))
    common = [name for name in COMMON if name in cache]
    return common, entries


def read_timezone(runtime):
    """Return (initialized, timezone) from profile.md without creating a profile."""
    profile_path = Path(runtime) / "profile.md"
    if profile_path.is_symlink():
        raise ValueError("Unsafe profile")
    if not profile_path.is_file():
        return False, None
    current = profile_fields(runtime).get("timezone") or None
    if not current:
        return False, None
    return True, current


def write_timezone(runtime, value):
    """Validate and atomically save `timezone` in an existing profile.md."""
    selected = validate_timezone(value)
    profile_path = Path(runtime) / "profile.md"
    if profile_path.is_symlink():
        raise ValueError("Unsafe profile")
    if not profile_path.is_file():
        raise ValueError("Initialize your profile before changing the time zone.")
    return set_profile_fields(runtime, {"timezone": selected})["timezone"]
