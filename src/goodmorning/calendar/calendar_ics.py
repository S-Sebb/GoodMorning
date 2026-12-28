"""Published ICS feeds (Outlook, Google, iCloud): fetch, expand and apply to the schedule.

A feed is the whole calendar, so an event that disappears from the window is
applied as a cancellation. Unsupported content stops the batch; nothing is imported.
"""

import http.client
import ipaddress
import json
import re
import socket
import ssl
import zlib
from dataclasses import dataclass, replace
from datetime import UTC, datetime, timedelta
from pathlib import Path
from urllib.parse import urljoin, urlsplit
from zoneinfo import ZoneInfo

from .calendar_recurrence import expand, occurrence_id
from .calendar_store import FIELDS, endpoints, normalize

MAX_BYTES = 10_000_000
MAX_REDIRECTS = 5
FEED_DAYS = 30
WINDOWS = json.loads((Path(__file__).parent / "windows_zones.json").read_text())
ESCAPES = {"n": "\n", "N": "\n", ",": ",", ";": ";", "\\": "\\"}

_UNFOLD_RE = re.compile(r"\r?\n[ \t]")
_LINE_RE = re.compile(r'((?:[^:"]|"[^"]*")*):(.*)')
_PARAM_RE = re.compile(r'(?:[^;"]|"[^"]*")+')
_UNESCAPE_RE = re.compile(r"\\(.)")
_DATE_RE = re.compile(r"\d{8}")
_DURATION_RE = re.compile(
    r"([+-])?P(?:(\d+)W)?(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?)?"
)


class _ParsedFeed(str):
    """A validated ICS string carrying its parsed VEVENT components to avoid double-parsing."""

    __slots__ = ("_components",)

    def __new__(cls, text, components):
        obj = super().__new__(cls, text)
        obj._components = components
        return obj


@dataclass
class Item:
    external_id: str
    occurrence_id: str
    subject: str
    start: datetime
    end: datetime
    all_day: bool
    location: str
    notes: str
    status: str


def _is_ip_literal(hostname):
    candidate = hostname.split("%", 1)[0]
    try:
        ipaddress.ip_address(candidate)
        return True
    except ValueError:
        pass
    try:
        socket.inet_aton(candidate)
        return True
    except OSError:
        return False


def _is_public_ip(raw_ip):
    ip = ipaddress.ip_address(raw_ip.split("%", 1)[0])
    if isinstance(ip, ipaddress.IPv6Address) and ip.ipv4_mapped is not None:
        return False
    return (
        ip.is_global
        and not ip.is_private
        and not ip.is_loopback
        and not ip.is_link_local
        and not ip.is_multicast
        and not ip.is_reserved
        and not ip.is_unspecified
    )


def public_target(url):
    if not isinstance(url, str) or any(c.isspace() or ord(c) < 32 for c in url):
        raise ValueError("calendar feed needs a public https link")
    parts = urlsplit(url)
    try:
        port = parts.port
    except ValueError as exc:
        raise ValueError("calendar feed needs a public https link") from exc
    if (
        parts.scheme != "https"
        or not parts.hostname
        or parts.username is not None
        or parts.password is not None
        or port not in (None, 443)
        or _is_ip_literal(parts.hostname)
    ):
        raise ValueError("calendar feed needs a public https link")
    addresses = socket.getaddrinfo(parts.hostname, 443, type=socket.SOCK_STREAM)
    if not addresses or any(not _is_public_ip(item[4][0]) for item in addresses):
        raise ValueError("private or non-global calendar feed destination refused")
    validated = list(dict.fromkeys(item[4][0] for item in addresses))
    return parts, validated


class PinnedHTTPS(http.client.HTTPSConnection):
    def __init__(self, host, addresses, timeout):
        super().__init__(host, timeout=timeout, context=ssl.create_default_context())
        self.addresses = (
            (addresses,) if isinstance(addresses, str) else tuple(addresses)
        )

    def connect(self):
        last_error = None
        for address in self.addresses:
            try:
                connection = socket.create_connection((address, 443), self.timeout)
            except OSError as exc:
                last_error = exc
                continue
            try:
                self.sock = self._context.wrap_socket(
                    connection, server_hostname=self.host
                )
                return
            except Exception:
                connection.close()
                raise
        if last_error is not None:
            raise last_error
        raise OSError("no validated calendar feed address available")


def _read_body(response):
    encoding = (response.getheader("Content-Encoding") or "").strip().lower()
    if encoding in ("", "identity"):
        data = response.read(MAX_BYTES + 1)
        if len(data) > MAX_BYTES:
            raise ValueError("calendar feed is too large; nothing imported")
        return data
    if encoding != "gzip":
        raise ValueError(
            f"unsupported calendar feed encoding {encoding!r}; nothing imported"
        )
    decompressor = zlib.decompressobj(16 + zlib.MAX_WBITS)
    out = bytearray()
    compressed_total = 0
    saw_member = False
    in_member = False
    try:
        while True:
            chunk = response.read(65536)
            if not chunk:
                break
            compressed_total += len(chunk)
            if compressed_total > MAX_BYTES:
                raise ValueError("calendar feed is too large; nothing imported")
            buf = chunk
            while buf:
                in_member = True
                remaining = MAX_BYTES - len(out)
                out.extend(decompressor.decompress(buf, remaining + 1))
                if len(out) > MAX_BYTES or decompressor.unconsumed_tail:
                    raise ValueError("calendar feed is too large; nothing imported")
                if not decompressor.eof:
                    break
                out.extend(decompressor.flush(MAX_BYTES - len(out) + 1))
                if len(out) > MAX_BYTES or decompressor.unconsumed_tail:
                    raise ValueError("calendar feed is too large; nothing imported")
                saw_member = True
                in_member = False
                buf = decompressor.unused_data
                decompressor = zlib.decompressobj(16 + zlib.MAX_WBITS)
    except zlib.error as exc:
        raise ValueError(
            "calendar feed gzip body is invalid; nothing imported"
        ) from exc
    if not saw_member or in_member:
        raise ValueError("calendar feed gzip stream is incomplete; nothing imported")
    return bytes(out)


def _parse_components(text, *, validate=False):
    stack = []
    calendars = 0
    components, current, depth = [], None, 0
    for name, params, value in lines(text):
        if name == "BEGIN":
            comp = value.strip().upper()
            if validate and (not comp or (not stack and comp != "VCALENDAR")):
                raise ValueError(
                    "calendar feed is not a valid ICS calendar; nothing imported"
                )
            if validate:
                stack.append(comp)
            if current is None:
                if comp == "VEVENT":
                    current, depth = [], 0
            else:
                depth += 1
        elif name == "END":
            comp = value.strip().upper()
            if validate:
                if not stack or stack[-1] != comp:
                    raise ValueError(
                        "calendar feed is not a valid ICS calendar; nothing imported"
                    )
                stack.pop()
                if not stack and comp == "VCALENDAR":
                    calendars += 1
            if current is not None:
                if depth > 0:
                    depth -= 1
                elif comp == "VEVENT":
                    components.append(current)
                    current = None
        elif current is not None and depth == 0:
            current.append((name, params, value))
    if validate and (calendars == 0 or stack):
        raise ValueError("calendar feed is not a valid ICS calendar; nothing imported")
    return components


def _validate_ics(text):
    return _parse_components(text, validate=True)


def fetch(url):
    for _ in range(MAX_REDIRECTS + 1):
        parts, addresses = public_target(url)
        connection = PinnedHTTPS(parts.hostname, addresses, timeout=8)
        try:
            path = parts.path or "/"
            if parts.query:
                path += "?" + parts.query
            connection.request(
                "GET",
                path,
                headers={
                    "User-Agent": "GoodMorning calendar sync",
                    "Accept-Encoding": "gzip, identity",
                },
            )
            response = connection.getresponse()
            if response.status in (301, 302, 303, 307, 308):
                location = response.getheader("Location")
                if not location:
                    raise ValueError(
                        "calendar feed redirect is missing a location; nothing imported"
                    )
                url = urljoin(url, location)
                continue
            if not (200 <= response.status < 300):
                raise ValueError(
                    f"calendar feed returned HTTP {response.status}; nothing imported"
                )
            length = response.getheader("Content-Length")
            if length:
                try:
                    parsed_length = int(length)
                except ValueError:
                    parsed_length = None
                if parsed_length is not None and parsed_length > MAX_BYTES:
                    raise ValueError("calendar feed is too large; nothing imported")
            data = _read_body(response)
        finally:
            connection.close()
        text = data.decode("utf-8-sig", "replace")
        components = _validate_ics(text)
        return _ParsedFeed(text, components)
    raise ValueError("too many calendar feed redirects; nothing imported")


def zone(name, fallback):
    if not name:
        return fallback
    name = WINDOWS.get(name, name)
    try:
        return UTC if name in ("UTC", "Etc/UTC") else ZoneInfo(name)
    except (KeyError, ValueError) as exc:
        raise ValueError(
            f"unsupported calendar feed timezone {name!r}; nothing imported"
        ) from exc


def lines(text):
    """Unfolded content lines as (NAME, params, value)."""
    for line in _UNFOLD_RE.sub("", text).splitlines():
        if '"' not in line:
            head, sep, value = line.partition(":")
            if not sep:
                continue
            if ";" not in head:
                yield head.upper(), {}, value
                continue
            name, *parts = head.split(";")
        else:
            match = _LINE_RE.match(line)
            if not match:
                continue
            name, *parts = _PARAM_RE.findall(match[1]) or [""]
            value = match[2]
        params = {
            key.upper(): val.strip('"')
            for key, _, val in (p.partition("=") for p in parts)
        }
        yield name.upper(), params, value


def unescape(value):
    if "\\" not in value:
        return value
    return _UNESCAPE_RE.sub(lambda m: ESCAPES.get(m[1], m[1]), value)


def text(value):
    return unescape(value).strip()


def stamp(value, params, fallback):
    if params.get("VALUE") == "DATE" or _DATE_RE.fullmatch(value):
        return datetime.strptime(value, "%Y%m%d").replace(tzinfo=fallback), True
    if value.endswith("Z"):
        return datetime.strptime(value, "%Y%m%dT%H%M%SZ").replace(tzinfo=UTC), False
    return datetime.strptime(value, "%Y%m%dT%H%M%S").replace(
        tzinfo=zone(params.get("TZID"), fallback)
    ), False


def _duration_parts(value):
    """Split an ICS DURATION into (nominal_calendar_days, elapsed_time)."""
    match = _DURATION_RE.fullmatch(value)
    if not match:
        raise ValueError("unsupported calendar feed duration; nothing imported")
    weeks, days, hours, minutes, seconds = (int(v or 0) for v in match.groups()[1:])
    sign = -1 if match.group(1) == "-" else 1
    nominal = timedelta(weeks=weeks, days=days) * sign
    elapsed = timedelta(hours=hours, minutes=minutes, seconds=seconds) * sign
    return nominal, elapsed


def duration(value):
    nominal, elapsed = _duration_parts(value)
    return nominal + elapsed


def _is_nonexistent(value):
    if not isinstance(value.tzinfo, ZoneInfo):
        return False
    return value.astimezone(UTC).astimezone(value.tzinfo).replace(
        tzinfo=None
    ) != value.replace(tzinfo=None)


def _normalize_nonexistent(value):
    if not _is_nonexistent(value):
        return value
    return value.astimezone(UTC).astimezone(value.tzinfo)


def _dst_transition(value):
    """Find the exact post-transition local instant for a spring-forward gap time."""
    tz = value.tzinfo
    lo = int(value.replace(fold=1).astimezone(UTC).timestamp())
    hi = int(value.replace(fold=0).astimezone(UTC).timestamp())
    if lo >= hi:
        return value.astimezone(UTC).astimezone(tz)
    target_off = datetime.fromtimestamp(hi, tz).utcoffset()
    while lo < hi:
        mid = (lo + hi) // 2
        if datetime.fromtimestamp(mid, tz).utcoffset() == target_off:
            hi = mid
        else:
            lo = mid + 1
    return datetime.fromtimestamp(lo, tz)


def _apply_duration(begin, nominal, elapsed, all_day):
    if all_day:
        return begin + nominal + elapsed
    mid = _normalize_nonexistent(begin + nominal) if nominal else begin
    return (mid.astimezone(UTC) + elapsed).astimezone(begin.tzinfo)


def _sequence(first):
    raw = first.get("SEQUENCE", ({}, "0"))[1].strip()
    try:
        return int(raw) if raw else 0
    except ValueError:
        return 0


def events(feed, start, end, tz):
    """Every occurrence overlapping [start, end), with stable source identities."""
    components = (
        feed._components
        if isinstance(feed, _ParsedFeed)
        else _parse_components(feed, validate=False)
    )
    start_utc = start.astimezone(UTC)
    end_utc = end.astimezone(UTC)

    def overlaps(begin, finish, all_day):
        if all_day:
            return finish > start and begin < end
        return finish.astimezone(UTC) > start_utc and begin.astimezone(UTC) < end_utc

    masters, overrides, singles, items = {}, {}, {}, []
    for props in components:
        first = {}
        for name, params, value in props:
            first.setdefault(name, (params, value))
        if "UID" not in first or "DTSTART" not in first:
            raise ValueError(
                "calendar feed event without UID or start; nothing imported"
            )
        raw_begin, all_day = stamp(first["DTSTART"][1], first["DTSTART"][0], tz)
        begin_gap = (not all_day) and _is_nonexistent(raw_begin)
        begin = _normalize_nonexistent(raw_begin) if begin_gap else raw_begin
        dur_parts = None
        if "DTEND" in first:
            raw_finish = stamp(first["DTEND"][1], first["DTEND"][0], tz)[0]
            finish_gap = (not all_day) and _is_nonexistent(raw_finish)
            finish = _normalize_nonexistent(raw_finish) if finish_gap else raw_finish
            if (
                begin_gap
                and not finish_gap
                and raw_finish.tzinfo == raw_begin.tzinfo
                and raw_finish.replace(tzinfo=None) > raw_begin.replace(tzinfo=None)
                and finish.astimezone(UTC) <= begin.astimezone(UTC)
            ):
                trans = _dst_transition(raw_begin)
                if finish.astimezone(UTC) > trans.astimezone(UTC):
                    begin = trans
                else:
                    wall_delta = raw_finish.replace(tzinfo=None) - raw_begin.replace(
                        tzinfo=None
                    )
                    begin = trans
                    finish = (trans.astimezone(UTC) + wall_delta).astimezone(
                        trans.tzinfo
                    )
        elif "DURATION" in first:
            dur_parts = _duration_parts(first["DURATION"][1])
            finish = _apply_duration(begin, dur_parts[0], dur_parts[1], all_day)
        else:
            finish = begin + timedelta(days=all_day)
        if (
            finish <= begin
            if all_day
            else finish.astimezone(UTC) <= begin.astimezone(UTC)
        ):
            raise ValueError(
                "calendar feed event without a positive duration; nothing imported"
            )
        seq = _sequence(first)
        item = Item(
            text(first["UID"][1]),
            "",
            text(first.get("SUMMARY", ({}, ""))[1]) or "(no title)",
            begin,
            finish,
            all_day,
            text(first.get("LOCATION", ({}, ""))[1]),
            unescape(first.get("DESCRIPTION", ({}, ""))[1]),
            "cancelled"
            if first.get("STATUS", ({}, ""))[1].upper() == "CANCELLED"
            else "confirmed",
        )
        if "RECURRENCE-ID" in first:
            original, rec_all_day = stamp(
                first["RECURRENCE-ID"][1], first["RECURRENCE-ID"][0], tz
            )
            rec_id = occurrence_id(original, rec_all_day)
            bucket = overrides.setdefault(item.external_id, {})
            existing = bucket.get(rec_id)
            if existing is None or seq >= existing[0]:
                bucket[rec_id] = (seq, replace(item, occurrence_id=rec_id))
            continue
        rules = []
        for name, params, value in props:
            if name in ("RRULE", "RDATE", "EXDATE"):
                # The expander only knows IANA zones; feeds may name Windows zones.
                head = name + "".join(
                    f";{k}={getattr(zone(v, tz), 'key', 'UTC') if k == 'TZID' else v}"
                    for k, v in params.items()
                )
                rules.append(head + ":" + value)
        if rules:
            existing_master = masters.get(item.external_id)
            if existing_master is None or seq >= existing_master[0]:
                masters[item.external_id] = (seq, item, rules, dur_parts, raw_begin)
        else:
            existing_single = singles.get(item.external_id)
            if existing_single is None or seq >= existing_single[0]:
                singles[item.external_id] = (seq, item)
    for _, item in singles.values():
        if overlaps(item.start, item.end, item.all_day):
            items.append(item)
    for key, (_, master, rules, dur_parts, seed_start) in masters.items():
        if dur_parts is not None:
            nominal, elapsed = dur_parts
            span = (
                nominal + elapsed
                if master.all_day
                else nominal
                + elapsed
                + (timedelta(hours=2) if nominal else timedelta())
            )
            length = None
        else:
            length = (
                master.end - master.start
                if master.all_day
                else master.end.astimezone(UTC) - master.start.astimezone(UTC)
            )
            span = length
        moved = {rec_id: ov for rec_id, (_, ov) in overrides.pop(key, {}).items()}
        has_exdate = any(r.startswith("EXDATE") for r in rules)
        window_start = (
            None
            if (moved and has_exdate)
            else (
                start - span
                if master.all_day
                else (start_utc - span).astimezone(start.tzinfo)
            )
        )
        expand_end = end
        if not master.all_day:
            if window_start is not None:
                try:
                    window_start = (
                        window_start.astimezone(UTC) - timedelta(hours=2)
                    ).astimezone(start.tzinfo)
                except OverflowError:
                    window_start = None
            try:
                expand_end = (end.astimezone(UTC) + timedelta(hours=2)).astimezone(
                    end.tzinfo
                )
            except OverflowError:
                expand_end = end
        for begin, excluded in expand(
            rules, seed_start, expand_end, master.all_day, start=window_start
        ):
            identity = occurrence_id(begin, master.all_day)
            if not master.all_day and _is_nonexistent(begin):
                begin = (
                    master.start
                    if begin == seed_start
                    else _normalize_nonexistent(begin)
                )
            if dur_parts is not None:
                finish = _apply_duration(
                    begin, dur_parts[0], dur_parts[1], master.all_day
                )
            else:
                finish = (
                    begin + length
                    if master.all_day
                    else (begin.astimezone(UTC) + length).astimezone(begin.tzinfo)
                )
            override = moved.pop(identity, None)
            in_window = overlaps(begin, finish, master.all_day)
            if override is not None:
                if in_window or overlaps(
                    override.start, override.end, override.all_day
                ):
                    items.append(
                        replace(override, status="cancelled") if excluded else override
                    )
            elif in_window:
                items.append(
                    replace(
                        master,
                        start=begin,
                        end=finish,
                        occurrence_id=identity,
                        status="cancelled" if excluded else master.status,
                    )
                )
        items.extend(o for o in moved.values() if overlaps(o.start, o.end, o.all_day))
    for bucket in overrides.values():
        items.extend(
            o for _, o in bucket.values() if overlaps(o.start, o.end, o.all_day)
        )
    if len(items) > 10000:
        raise ValueError("calendar feed exceeds occurrence limit; nothing imported")
    return sorted(
        items, key=lambda i: (i.start.astimezone(UTC), i.external_id, i.occurrence_id)
    )


def batch(items, tzname):
    out = []
    for item in items:
        data = {
            "external_id": item.external_id,
            "occurrence_id": item.occurrence_id,
            "subject": item.subject,
            "start": item.start.isoformat(),
            "end": item.end.isoformat(),
            "location": item.location,
            "notes": item.notes,
            "status": item.status,
        }
        if item.all_day:
            if not tzname:
                raise ValueError(
                    "all-day feed events need the calendar timezone; nothing imported"
                )
            data.update(
                all_day=True,
                timezone=tzname,
                start=item.start.date().isoformat(),
                end=item.end.date().isoformat(),
            )
        out.append(data)
    return out


def sync(store, source, feed, start, end, tz, tzname, actor):
    """Apply the feed's window; previously imported events missing from it become cancellations."""
    staged = batch(events(feed, start, end, tz), tzname)
    staged_by_key = {(e["external_id"], e["occurrence_id"]): e for e in staged}
    present = set(staged_by_key)
    with store.con:
        store.con.execute("BEGIN IMMEDIATE")
        rows = store.con.execute(
            "SELECT id,external_id,occurrence_id,raw_json,approved_json FROM events WHERE source=?",
            (source,),
        ).fetchall()
        existing_keys = {(r["external_id"], r["occurrence_id"]) for r in rows}
        migrations = []
        effective_rows = []
        for row in rows:
            if row["raw_json"] is None:
                continue
            occ_id = row["occurrence_id"]
            raw = json.loads(row["raw_json"])
            approved = json.loads(row["approved_json"]) if row["approved_json"] else {}
            meta = raw if raw.get("all_day") and raw.get("timezone") else approved
            if (
                meta.get("all_day")
                and meta.get("timezone")
                and re.fullmatch(r"-?\d+", occ_id)
            ):
                try:
                    legacy_day = (
                        datetime.fromtimestamp(int(occ_id) / 1_000_000, UTC)
                        .astimezone(ZoneInfo(meta["timezone"]))
                        .date()
                        .isoformat()
                    )
                except (ValueError, OverflowError, OSError, KeyError):
                    legacy_day = None
                if (
                    legacy_day is not None
                    and (row["external_id"], legacy_day) in present
                    and (row["external_id"], legacy_day) not in existing_keys
                ):
                    migrations.append((legacy_day, row["id"]))
                    existing_keys.discard((row["external_id"], occ_id))
                    existing_keys.add((row["external_id"], legacy_day))
                    occ_id = legacy_day
            effective_rows.append((row["external_id"], occ_id, raw))
        if migrations:
            store.con.executemany(
                "UPDATE events SET occurrence_id=? WHERE id=?", migrations
            )
        for ext_id, occ_id, raw in effective_rows:
            item = staged_by_key.get((ext_id, occ_id))
            if item is not None:
                if (
                    item.get("all_day")
                    and raw.get("all_day")
                    and raw.get("status") != "cancelled"
                    and raw.get("timezone")
                ):
                    normalized = normalize(
                        {k: v for k, v in item.items() if k in FIELDS}
                    )
                    if {k: v for k, v in normalized.items() if k != "timezone"} == {
                        k: v for k, v in raw.items() if k != "timezone"
                    }:
                        item["timezone"] = raw["timezone"]
                continue
            if raw.get("status") == "cancelled":
                continue
            begin, finish = endpoints(raw, tz)
            if finish > start and begin < end:
                staged.append(
                    {
                        "external_id": ext_id,
                        "occurrence_id": occ_id,
                        "status": "cancelled",
                    }
                )
        result = store.import_events(source, staged, actor)
    result["removed"] = len(staged) - len(present)
    return result


def refresh(runtime, day, kind):
    """Briefing start: sync a saved feed so the edition reports current changes, then mark it. Never blocks the briefing."""
    from goodmorning.runtime_files import calendar_config, calendar_path, profile_fields

    from .calendar_store import CalendarStore

    config = calendar_config(runtime)
    path = calendar_path(runtime, config=config)
    if not path.is_file():
        return None
    started = datetime.now(UTC).isoformat()
    try:
        store = CalendarStore(str(path))
        try:
            store.apply_pending("calendar-feed")
            if not config.get("ics_url"):
                return None
            tzname = profile_fields(runtime).get("timezone") or config.get("timezone")
            tz = ZoneInfo(tzname)
            start = datetime.fromisoformat(day).replace(tzinfo=tz)
            return sync(
                store,
                config.get("ics_source") or "ics",
                fetch(config["ics_url"]),
                start,
                start + timedelta(days=FEED_DAYS),
                tz,
                tzname,
                "calendar-feed",
            )
        finally:
            store.mark(f"{day}.{kind}", started)
            store.close()
    except Exception as error:  # The edition still runs on the saved schedule.
        return {"unavailable": type(error).__name__}
