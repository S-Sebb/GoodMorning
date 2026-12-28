"""Bounded expansion of common ICS recurrence properties (stdlib only).

Unknown rule parts fail closed. This is not a general ICS file parser.
"""

import calendar
import functools
import re
from datetime import UTC, date, datetime, timedelta
from zoneinfo import ZoneInfo

WEEKDAYS = {
    name: n for n, name in enumerate(("MO", "TU", "WE", "TH", "FR", "SA", "SU"))
}
MAX_DAYS = 200000
MAX_OCCURRENCES = 10000

_DATE_RE = re.compile(r"\d{8}")
_DATETIME_RE = re.compile(r"\d{8}T\d{6}Z?")
_BYDAY_RE = re.compile(r"([+-]?\d+)?(MO|TU|WE|TH|FR|SA|SU)")
_FOLD_RE = re.compile(r"\r?\n[ \t]")


@functools.lru_cache(maxsize=2048)
def _monthrange(year, month):
    return calendar.monthrange(year, month)


def recurrence_zone(name, fallback):
    if not name:
        return fallback
    if name in ("UTC", "Etc/UTC", "Z"):
        return UTC
    try:
        return ZoneInfo(name)
    except (KeyError, ValueError) as exc:
        raise ValueError("unsupported recurrence timezone; nothing imported") from exc


def occurrence_id(stamp, all_day=False):
    if all_day:
        return stamp.date().isoformat()
    return str(int(stamp.astimezone(UTC).timestamp() * 1000000))


def _date(value, zone, date_only=False):
    if _DATE_RE.fullmatch(value):
        return datetime.strptime(value, "%Y%m%d").replace(tzinfo=zone)
    if date_only:
        raise ValueError("all-day recurrence requires DATE values")
    if _DATETIME_RE.fullmatch(value):
        utc = value.endswith("Z")
        parsed = datetime.strptime(value.rstrip("Z"), "%Y%m%dT%H%M%S").replace(
            tzinfo=UTC if utc else zone
        )
        if not utc:
            return parsed
        try:
            return parsed.astimezone(zone)
        except OverflowError:
            return parsed
    raise ValueError("unsupported recurrence date")


def _rule(value, seed, stop, all_day, start=None):
    pairs = [part.split("=", 1) for part in value.split(";")]
    if any(len(pair) != 2 for pair in pairs) or len({p[0] for p in pairs}) != len(
        pairs
    ):
        raise ValueError("malformed recurrence rule")
    rule = dict(pairs)
    allowed = {
        "FREQ",
        "INTERVAL",
        "COUNT",
        "UNTIL",
        "BYDAY",
        "BYMONTHDAY",
        "BYMONTH",
        "BYSETPOS",
        "WKST",
    }
    if set(rule) - allowed or rule.get("FREQ") not in (
        "DAILY",
        "WEEKLY",
        "MONTHLY",
        "YEARLY",
    ):
        raise ValueError("unsupported recurrence rule frequency or component")
    freq = rule["FREQ"]
    interval = int(rule.get("INTERVAL", "1"))
    count = int(rule["COUNT"]) if "COUNT" in rule else None
    if (
        interval < 1
        or (count is not None and count < 1)
        or ("COUNT" in rule and "UNTIL" in rule)
    ):
        raise ValueError("invalid recurrence interval/count/until")
    until = _date(rule["UNTIL"], seed.tzinfo, all_day) if "UNTIL" in rule else None
    wkst = WEEKDAYS.get(rule.get("WKST", "MO"))
    if wkst is None:
        raise ValueError("invalid recurrence week start")

    def integers(key, low, high, nonzero=False):
        values = [int(v) for v in rule[key].split(",")] if key in rule else []
        if any(v < low or v > high or (nonzero and v == 0) for v in values):
            raise ValueError("invalid recurrence " + key)
        return values

    months = integers("BYMONTH", 1, 12)
    monthdays = integers("BYMONTHDAY", -31, 31, True)
    positions = integers("BYSETPOS", -366, 366, True)
    weekdays = []
    for item in rule.get("BYDAY", "").split(",") if "BYDAY" in rule else []:
        match = _BYDAY_RE.fullmatch(item)
        if not match:
            raise ValueError("invalid recurrence BYDAY")
        ordinal = int(match[1]) if match[1] else None
        if ordinal is not None and (
            ordinal == 0 or abs(ordinal) > 53 or freq in ("DAILY", "WEEKLY")
        ):
            raise ValueError("unsupported recurrence BYDAY ordinal")
        weekdays.append((ordinal, WEEKDAYS[match[2]]))
    if freq == "WEEKLY" and monthdays:
        raise ValueError("BYMONTHDAY is invalid for weekly recurrence")
    if positions and not (months or monthdays or weekdays):
        raise ValueError("BYSETPOS requires another BY component")
    first = seed.date()
    if (stop.date() - first).days > MAX_DAYS:
        raise ValueError("recurrence expansion exceeds history limit")

    seed_tz = seed.tzinfo
    seed_timetz = seed.timetz()
    seed_utc = None if all_day else seed.astimezone(UTC)
    until_utc = None if (all_day or until is None) else until.astimezone(UTC)
    stop_utc = None if all_day else stop.astimezone(UTC)
    start_utc = None if (all_day or start is None) else start.astimezone(UTC)
    needs_tz_check = not all_day and isinstance(seed_tz, ZoneInfo)

    # Rules without COUNT can fast-forward directly to the active period near `start`.
    skip_before = None
    if count is None and start is not None:
        win_date = start.date() if all_day else start.astimezone(seed_tz).date()
        skip_before = win_date - timedelta(days=1) if win_date > date.min else date.min

    # Finish the last period so BYSETPOS is evaluated against its whole set.
    last = stop.date()
    if until is not None:
        if all_day:
            until_date = until.date()
        else:
            try:
                until_local = until.astimezone(seed_tz).date()
                until_date = (
                    until_local + timedelta(days=1)
                    if until_local < date.max
                    else date.max
                )
            except OverflowError:
                until_date = date.max if until.year >= 5000 else date.min
        last = min(last, until_date)
    if freq == "WEEKLY":
        pad = 6 - (last.weekday() - wkst) % 7
        last = date.max if (date.max - last).days < pad else last + timedelta(days=pad)
    elif freq == "MONTHLY":
        last = last.replace(day=_monthrange(last.year, last.month)[1])
    elif freq == "YEARLY":
        last = last.replace(month=12, day=31)

    emitted = 0

    def make_stamp(d):
        stamp = datetime.combine(d, seed_timetz)
        # RFC 5545: nonexistent local times are ignored and not counted; date-only all-day events are floating dates.
        if needs_tz_check and stamp.astimezone(UTC).astimezone(seed_tz).replace(
            tzinfo=None
        ) != stamp.replace(tzinfo=None):
            return None
        return stamp

    def emit_period(candidates):
        nonlocal emitted
        if positions:
            candidates = sorted(
                {
                    candidates[p - 1 if p > 0 else p]
                    for p in positions
                    if abs(p) <= len(candidates)
                },
                key=None if all_day else lambda s: s.astimezone(UTC),
            )
        for stamp in candidates:
            if all_day:
                if stamp < seed:
                    continue
                if until is not None and stamp > until:
                    return True
                emitted += 1
                if stamp < stop and (start is None or stamp >= start):
                    yield stamp
            else:
                stamp_utc = stamp.astimezone(UTC)
                if stamp_utc < seed_utc:
                    continue
                if until_utc is not None and stamp_utc > until_utc:
                    return True
                emitted += 1
                if stamp_utc < stop_utc and (
                    start_utc is None or stamp_utc >= start_utc
                ):
                    yield stamp
            if count is not None and emitted >= count:
                return True
        return False

    months_set = set(months) if months else None
    monthdays_set = set(monthdays) if monthdays else None

    def month_matching_days(year, month):
        first_wd, length = _monthrange(year, month)
        if not monthdays and not weekdays:
            return [first.day] if first.day <= length else []
        valid_md = None
        if monthdays:
            valid_md = {
                d
                for d in (v if v > 0 else length + 1 + v for v in monthdays)
                if 1 <= d <= length
            }
            if not valid_md:
                return []
            if not weekdays:
                return sorted(valid_md)
        wd_days = set()
        for ordinal, wd in weekdays:
            d0 = 1 + (wd - first_wd) % 7
            occ = list(range(d0, length + 1, 7))
            if ordinal is None:
                wd_days.update(occ)
            elif ordinal > 0:
                if ordinal <= len(occ):
                    wd_days.add(occ[ordinal - 1])
            elif -ordinal <= len(occ):
                wd_days.add(occ[ordinal])
        if valid_md is not None:
            wd_days &= valid_md
        return sorted(wd_days)

    if freq == "DAILY":
        if positions and not (1 in positions or -1 in positions):
            return
        weekday_set = {wd for _, wd in weekdays} if weekdays else None
        max_diff = (last - first).days
        diff = 0
        if skip_before is not None and skip_before > first:
            raw_diff = (skip_before - first).days
            rem = raw_diff % interval
            diff = raw_diff if rem == 0 else raw_diff + (interval - rem)
        while diff <= max_diff:
            day = first + timedelta(days=diff)
            if (months_set and day.month not in months_set) or (
                weekday_set is not None and day.weekday() not in weekday_set
            ):
                diff += interval
                continue
            if monthdays_set:
                length = _monthrange(day.year, day.month)[1]
                if (
                    day.day not in monthdays_set
                    and (day.day - length - 1) not in monthdays_set
                ):
                    diff += interval
                    continue
            stamp = make_stamp(day)
            if stamp is not None:
                if all_day:
                    if until is not None and stamp > until:
                        return
                    emitted += 1
                    if stamp < stop and (start is None or stamp >= start):
                        yield stamp
                else:
                    stamp_utc = stamp.astimezone(UTC)
                    if until_utc is not None and stamp_utc > until_utc:
                        return
                    emitted += 1
                    if stamp_utc < stop_utc and (
                        start_utc is None or stamp_utc >= start_utc
                    ):
                        yield stamp
                if count is not None and emitted >= count:
                    return
            diff += interval
        return

    if freq == "WEEKLY":
        week_anchor = first - timedelta(days=(first.weekday() - wkst) % 7)
        weekday_set = {wd for _, wd in weekdays} if weekdays else {first.weekday()}
        matching_offsets = tuple(
            off for off in range(7) if (wkst + off) % 7 in weekday_set
        )
        max_week_idx = (last - week_anchor).days // 7
        week_idx = 0
        if skip_before is not None and skip_before > week_anchor:
            w_idx = (skip_before - week_anchor).days // 7
            rem = w_idx % interval
            week_idx = w_idx if rem == 0 else w_idx + (interval - rem)
        while week_idx <= max_week_idx:
            w_start = week_anchor + timedelta(days=week_idx * 7)
            candidates = []
            for off in matching_offsets:
                d = w_start + timedelta(days=off)
                if d > last:
                    break
                if months_set and d.month not in months_set:
                    continue
                if not positions and skip_before is not None and d < skip_before:
                    continue
                stamp = make_stamp(d)
                if stamp is not None:
                    candidates.append(stamp)
            if candidates and (yield from emit_period(candidates)):
                return
            week_idx += interval
        return

    if freq == "MONTHLY":
        m_idx = 0
        if skip_before is not None and skip_before > first:
            diff_m = (
                (skip_before.year - first.year) * 12 + skip_before.month - first.month
            )
            rem = diff_m % interval
            m_idx = diff_m if rem == 0 else diff_m + (interval - rem)
        base_m = first.year * 12 + (first.month - 1)
        last_m = last.year * 12 + (last.month - 1)
        while base_m + m_idx <= last_m:
            y, m0 = divmod(base_m + m_idx, 12)
            m = m0 + 1
            if not months_set or m in months_set:
                candidates = []
                for dom in month_matching_days(y, m):
                    d = date(y, m, dom)
                    if d > last:
                        break
                    if not positions and skip_before is not None and d < skip_before:
                        continue
                    stamp = make_stamp(d)
                    if stamp is not None:
                        candidates.append(stamp)
                if candidates and (yield from emit_period(candidates)):
                    return
            m_idx += interval
        return

    # YEARLY
    y_idx = 0
    if skip_before is not None and skip_before > first:
        diff_y = skip_before.year - first.year
        rem = diff_y % interval
        y_idx = diff_y if rem == 0 else diff_y + (interval - rem)
    year = first.year + y_idx
    last_year = last.year
    yearly_ordinal_weekdays = (
        bool(weekdays)
        and not months
        and any(ordinal is not None for ordinal, _ in weekdays)
    )
    target_months = (
        sorted(set(months))
        if months
        else [first.month]
        if (not monthdays and not weekdays)
        else list(range(1, 13))
    )
    while year <= last_year:
        candidates = []
        if yearly_ordinal_weekdays:
            jan1 = date(year, 1, 1)
            days_in_year = 366 if calendar.isleap(year) else 365
            jan1_wd = jan1.weekday()
            matched_dates = set()
            for ordinal, wd in weekdays:
                o0 = (wd - jan1_wd) % 7
                offs = list(range(o0, days_in_year, 7))
                if ordinal is None:
                    for o in offs:
                        matched_dates.add(jan1 + timedelta(days=o))
                elif ordinal > 0:
                    if ordinal <= len(offs):
                        matched_dates.add(jan1 + timedelta(days=offs[ordinal - 1]))
                elif -ordinal <= len(offs):
                    matched_dates.add(jan1 + timedelta(days=offs[ordinal]))
            for d in sorted(matched_dates):
                if d > last:
                    break
                if monthdays_set:
                    length = _monthrange(year, d.month)[1]
                    if (
                        d.day not in monthdays_set
                        and (d.day - length - 1) not in monthdays_set
                    ):
                        continue
                if not positions and skip_before is not None and d < skip_before:
                    continue
                stamp = make_stamp(d)
                if stamp is not None:
                    candidates.append(stamp)
        else:
            for m in target_months:
                for dom in month_matching_days(year, m):
                    d = date(year, m, dom)
                    if d > last:
                        break
                    if not positions and skip_before is not None and d < skip_before:
                        continue
                    stamp = make_stamp(d)
                    if stamp is not None:
                        candidates.append(stamp)
        if candidates and (yield from emit_period(candidates)):
            return
        year += interval


def expand(properties, seed, stop, all_day=False, start=None):
    """Return (start, excluded) pairs. Exclusions become explicit cancellations."""
    stop_utc = None if all_day else stop.astimezone(UTC)
    start_utc = None if (all_day or start is None) else start.astimezone(UTC)

    def in_bounds(stamp):
        if all_day:
            return stamp < stop and (start is None or stamp >= start)
        stamp_utc = stamp.astimezone(UTC)
        return stamp_utc < stop_utc and (start_utc is None or stamp_utc >= start_utc)

    included = {occurrence_id(seed, all_day): seed} if in_bounds(seed) else {}
    excluded = {}
    positive = False
    for raw in properties:
        line = _FOLD_RE.sub("", raw).strip()
        head, sep, value = line.partition(":")
        if not sep or "\n" in line or "\r" in line:
            raise ValueError("malformed recurrence property")
        parts = head.split(";")
        kind = parts[0].upper()
        params = {}
        for part in parts[1:]:
            key, sep, val = part.partition("=")
            if not sep or key.upper() in params:
                raise ValueError("malformed recurrence parameters")
            params[key.upper()] = val.strip('"')
        if kind == "RRULE":
            if params:
                raise ValueError("unsupported RRULE parameters")
            positive = True
            stamps = _rule(value.upper(), seed, stop, all_day, start=start)
        elif kind in ("RDATE", "EXDATE"):
            if set(params) - {"TZID", "VALUE"} or params.get(
                "VALUE", "DATE-TIME"
            ) not in ("DATE", "DATE-TIME"):
                raise ValueError("unsupported recurrence date parameters")
            zone = recurrence_zone(params.get("TZID"), seed.tzinfo)
            stamps = [
                _date(v, zone, all_day or params.get("VALUE") == "DATE")
                for v in value.split(",")
            ]
            positive = positive or kind == "RDATE"
        else:
            raise ValueError("unsupported recurrence property " + kind)
        target = excluded if kind == "EXDATE" else included
        for stamp in stamps:
            if in_bounds(stamp):
                target[occurrence_id(stamp, all_day)] = stamp
            if len(included) + len(excluded) > MAX_OCCURRENCES:
                raise ValueError("recurrence expansion exceeds occurrence limit")
    if not positive:
        raise ValueError("recurrence master has no supported inclusion rule")
    return [
        (stamp, key in excluded)
        for key, stamp in sorted(
            included.items(),
            key=lambda item: item[1] if all_day else item[1].astimezone(UTC),
        )
    ]
