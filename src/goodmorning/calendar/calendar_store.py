"""Transactional calendar storage. Imports apply to the schedule directly; history records each change for briefings."""

from __future__ import annotations

import hashlib
import json
import sqlite3
import uuid
from datetime import UTC, date, datetime, time, timedelta
from pathlib import Path

from .calendar_safety import clean_preparation, safe_value

FIELDS = {
    "subject",
    "start",
    "end",
    "timezone",
    "all_day",
    "location",
    "online",
    "organizer",
    "notes",
    "status",
    "repeat",
    "notice",
    "display",
}
IMPORT_FIELDS = (FIELDS - {"display"}) | {
    "external_id",
    "occurrence_id",
}  # Wording is the secretary's, never the provider's.


def encode(value) -> str:
    return json.dumps(
        safe_value(value), ensure_ascii=False, sort_keys=True, separators=(",", ":")
    )


def normalize(data: dict) -> dict:
    """Validate explicit offsets, or exclusive date endpoints for all-day events."""
    if not isinstance(data, dict) or set(data) - FIELDS:
        raise ValueError(
            "event must be an object containing only supported event fields"
        )
    out = safe_value(dict(data))
    status = out.setdefault("status", "confirmed")
    if status not in ("confirmed", "cancelled"):
        raise ValueError("status must be confirmed or cancelled")
    for key in FIELDS - {"all_day", "repeat", "notice", "display"}:
        if key in out and not isinstance(out[key], str):
            raise ValueError(f"{key} must be a string")
    for key in ("location", "online", "organizer", "notes"):
        if out.get(key) == "":
            out.pop(key)
    if "notice" in out:
        from goodmorning.records.task_store import check_notice

        check_notice(out["notice"], event=True)
    all_day = out.setdefault("all_day", False)
    if not isinstance(all_day, bool):
        raise ValueError("all_day must be a boolean")
    if "timezone" in out:
        from zoneinfo import ZoneInfo

        ZoneInfo(out["timezone"])
    if status == "cancelled" and "start" not in out and "end" not in out:
        return _worded(out)
    if not out.get("subject", "").strip():
        raise ValueError("subject is required")
    out["subject"] = out["subject"].strip()
    if all_day:
        from zoneinfo import ZoneInfo

        ZoneInfo(out.get("timezone", ""))  # No guessing the calendar's day boundary.
        start = date.fromisoformat(out.get("start", ""))
        end = date.fromisoformat(out.get("end", ""))
    else:
        start = datetime.fromisoformat(out.get("start", ""))
        end = datetime.fromisoformat(out.get("end", ""))
        if start.utcoffset() is None or end.utcoffset() is None:
            raise ValueError("start and end need explicit UTC offsets")
        start = start.astimezone(UTC)
        end = end.astimezone(UTC)
    if end <= start:
        raise ValueError("end must be after start; all-day end is exclusive")
    if "repeat" in out:
        rule = out["repeat"]
        if (
            not all_day
            or end != start + timedelta(days=1)
            or not isinstance(rule, dict)
            or set(rule) != {"yearly", "start"}
            or rule["yearly"] is not True
            or not isinstance(rule["start"], str)
            or date.fromisoformat(rule["start"]).isoformat() != rule["start"]
        ):
            raise ValueError(
                "annual observance needs one all-day date and repeat {yearly:true,start:YYYY-MM-DD}"
            )
        if (start.month, start.day) == (2, 29):
            raise ValueError(
                "clarification_required: define non-leap-year handling before recording an annual February 29 observance"
            )
        if rule["start"] > start.isoformat():
            raise ValueError(
                "annual series start must not follow its original approved occurrence"
            )
    out["start"], out["end"] = start.isoformat(), end.isoformat()
    return _worded(out)


def _worded(out):
    """The secretary's page wording, fingerprinted against the fields it describes."""
    if out.get("display") is not None:
        from goodmorning.records.display import check

        out["display"] = check(out["display"], "event", out)
    else:
        out.pop("display", None)
    return out


def _resolve_tz(tz, fallback: str | None = None):
    if tz is None:
        if fallback is None:
            return None
        from zoneinfo import ZoneInfo

        return ZoneInfo(fallback)
    if isinstance(tz, str):
        from zoneinfo import ZoneInfo

        return ZoneInfo(tz)
    return tz


def endpoints(data: dict, tz=None) -> tuple[datetime, datetime]:
    if data.get("all_day"):
        zone = _resolve_tz(tz, data["timezone"])
        return tuple(
            datetime.combine(date.fromisoformat(data[k]), time(), zone)
            for k in ("start", "end")
        )
    return tuple(datetime.fromisoformat(data[k]) for k in ("start", "end"))


class CalendarStore:
    def __init__(self, path: str, readonly=False):
        if readonly:
            self.con = sqlite3.connect(
                Path(path).resolve().as_uri() + "?mode=ro", uri=True, timeout=10
            )
            self.con.row_factory = sqlite3.Row
            try:
                version = self.con.execute("PRAGMA user_version").fetchone()[0]
                tables = {
                    r[0]
                    for r in self.con.execute(
                        "SELECT name FROM sqlite_master WHERE type='table'"
                    )
                }
                if version != 1 or not {"events", "history"} <= tables:
                    raise ValueError(
                        "unsupported calendar database; preserve it and inspect setup"
                    )
            except Exception:
                self.con.close()
                raise
            return
        Path(path).parent.mkdir(parents=True, exist_ok=True)
        self.con = sqlite3.connect(path, timeout=10)
        self.con.row_factory = sqlite3.Row
        version = self.con.execute("PRAGMA user_version").fetchone()[0]
        if version not in (0, 1):
            self.con.close()
            raise ValueError(f"unsupported calendar database version {version}")
        tables = {
            r[0]
            for r in self.con.execute(
                "SELECT name FROM sqlite_master WHERE type='table'"
            )
        }
        if (version == 0 and tables) or (
            version == 1 and not {"events", "history"} <= tables
        ):
            self.con.close()
            raise ValueError(
                "existing database is not a secretary calendar; choose another --db path"
            )
        self.con.execute("PRAGMA foreign_keys=ON")
        self.con.execute("PRAGMA journal_mode=WAL")
        self.con.executescript("""
            CREATE TABLE IF NOT EXISTS events (
                id TEXT PRIMARY KEY, source TEXT NOT NULL,
                external_id TEXT NOT NULL, occurrence_id TEXT NOT NULL DEFAULT '',
                raw_json TEXT, raw_hash TEXT, raw_revision INTEGER NOT NULL DEFAULT 0,
                review TEXT NOT NULL CHECK(review IN ('pending','approved','rejected')),
                approved_json TEXT, starts REAL, ends REAL,
                revision INTEGER NOT NULL,
                UNIQUE(source, external_id, occurrence_id)
            );
            CREATE INDEX IF NOT EXISTS events_window ON events(starts, ends);
            CREATE INDEX IF NOT EXISTS events_review ON events(review);
            CREATE TABLE IF NOT EXISTS history (
                seq INTEGER PRIMARY KEY, event_id TEXT NOT NULL REFERENCES events(id),
                revision INTEGER NOT NULL, action TEXT NOT NULL, actor TEXT NOT NULL,
                at TEXT NOT NULL, snapshot TEXT NOT NULL,
                UNIQUE(event_id, revision)
            );
            CREATE INDEX IF NOT EXISTS history_action_at ON history(action, at);
            CREATE TABLE IF NOT EXISTS editions (edition TEXT PRIMARY KEY, at TEXT NOT NULL, synced TEXT NOT NULL);
            PRAGMA user_version=1;
        """)

    def close(self):
        self.con.close()

    def get(self, event_id: str) -> dict:
        row = self.con.execute(
            "SELECT * FROM events WHERE id=?", (event_id,)
        ).fetchone()
        if row is None:
            import re

            if isinstance(event_id, str) and re.fullmatch("[0-9a-f]{16}", event_id):
                year = int(event_id[:4], 16)
                candidates = self.con.execute(
                    "SELECT * FROM events WHERE substr(id,1,12)=? AND json_type(approved_json,'$.repeat')='object'",
                    (event_id[4:],),
                ).fetchall()
                if 1 <= year <= 9999 and len(candidates) == 1:
                    projected = self.annual_occurrence(candidates[0], year)
                    if projected and projected["id"] == event_id:
                        out = dict(candidates[0])
                        out["id"] = event_id
                        out["raw"] = (
                            json.loads(out.pop("raw_json"))
                            if out.get("raw_json")
                            else None
                        )
                        out.pop("raw_json", None)
                        out.pop("approved_json")
                        out.update(
                            approved=projected["approved"],
                            series_event_id=candidates[0]["id"],
                            projected=True,
                        )
                        a, b = endpoints(out["approved"])
                        out.update(starts=a.timestamp(), ends=b.timestamp())
                        return out
            raise ValueError(f"unknown event {event_id}")
        out = dict(row)
        for key in ("raw_json", "approved_json"):
            value = out.pop(key)
            out[key.removesuffix("_json")] = json.loads(value) if value else None
        return out

    def annual_occurrence(
        self, row, year, *, _data=None, _prefix_count=None, _existing_ids=None
    ):
        data = (
            _data if _data is not None else normalize(json.loads(row["approved_json"]))
        )
        prefix_count = (
            _prefix_count
            if _prefix_count is not None
            else self.con.execute(
                "SELECT COUNT(*) FROM events WHERE substr(id,1,12)=? AND json_type(approved_json,'$.repeat')='object'",
                (row["id"][:12],),
            ).fetchone()[0]
        )
        if prefix_count != 1:
            raise ValueError(
                "annual series identity is ambiguous; preserve both sources and inspect"
            )
        original = date.fromisoformat(data["start"])
        target = date(year, original.month, original.day)
        if target == date.max or target.isoformat() < data["repeat"]["start"]:
            return None
        if target == original:
            return {"id": row["id"], "approved": data}
        identifier = format(year, "04x") + row["id"][:12]
        conflicts = (
            identifier in _existing_ids
            if _existing_ids is not None
            else bool(
                self.con.execute(
                    "SELECT 1 FROM events WHERE id=?", (identifier,)
                ).fetchone()
            )
        )
        if conflicts:
            raise ValueError(
                "annual occurrence identity conflicts with a saved event; preserve both and inspect"
            )
        data = {
            **data,
            "start": target.isoformat(),
            "end": (target + timedelta(days=1)).isoformat(),
        }
        return {"id": identifier, "approved": data}

    def _audit(self, event_id: str, action: str, actor: str):
        item = self.get(event_id)
        self.con.execute(
            "INSERT INTO history(event_id,revision,action,actor,at,snapshot) "
            "VALUES(?,?,?,?,?,?)",
            (
                event_id,
                item["revision"],
                action,
                actor,
                datetime.now(UTC).isoformat(),
                encode(item),
            ),
        )

    def _set_approved(self, event_id: str, data: dict):
        start, end = (None, None) if data["status"] == "cancelled" else endpoints(data)
        self.con.execute(
            "UPDATE events SET approved_json=?,starts=?,ends=? WHERE id=?",
            (
                encode(data),
                start.timestamp() if start else None,
                end.timestamp() if end else None,
                event_id,
            ),
        )

    def add(
        self, data: dict, actor: str = "secretary", external_id: str | None = None
    ) -> str:
        normalized = normalize(data)
        event_id = self.add_many([(normalized, external_id)], actor)[0]
        if self.get(event_id)["approved"] != normalized:
            raise ValueError(
                f"original event {event_id} was edited or cancelled; read --show before restoring it"
            )
        return event_id

    def add_many(self, items: list[tuple[dict, str | None]], actor: str) -> list[str]:
        validated = [(normalize(data), key) for data, key in items]
        if any(data["status"] != "confirmed" for data, _ in validated):
            raise ValueError("new custom events must be confirmed, not cancelled")
        ids = []
        with self.con:
            self.con.execute("BEGIN IMMEDIATE")
            for data, key in validated:
                key = key or hashlib.sha256(encode(data).encode()).hexdigest()
                old = self.con.execute(
                    "SELECT id FROM events WHERE source='custom' AND external_id=?",
                    (key,),
                ).fetchone()
                if old:
                    ids.append(old[0])
                    continue
                event_id = uuid.uuid4().hex[:16]
                self.con.execute(
                    "INSERT INTO events(id,source,external_id,review,revision) "
                    "VALUES(?,'custom',?,'approved',1)",
                    (event_id, key),
                )
                self._set_approved(event_id, data)
                self._audit(event_id, "add", actor)
                ids.append(event_id)
        return ids

    def import_events(
        self, source: str, events: list[dict], actor: str = "secretary"
    ) -> dict:
        if not isinstance(source, str) or not source.strip() or source == "custom":
            raise ValueError("imports need a nonempty source other than custom")
        if source != source.strip():
            raise ValueError("source must not have leading or trailing whitespace")
        if not isinstance(events, list):
            raise ValueError("events must be a list")
        validated, seen = [], set()
        for item in events:
            if not isinstance(item, dict) or set(item) - IMPORT_FIELDS:
                raise ValueError("unsupported import fields")
            key, occurrence = item.get("external_id"), item.get("occurrence_id", "")
            if not isinstance(key, str) or not key or not isinstance(occurrence, str):
                raise ValueError("external_id required; occurrence_id must be a string")
            if (key, occurrence) in seen:
                raise ValueError("duplicate source identity in import batch")
            seen.add((key, occurrence))
            data = normalize({k: v for k, v in item.items() if k in FIELDS})
            validated.append((key, occurrence, data))
        result = {"new": 0, "changed": 0, "unchanged": 0}

        def apply_batch():
            for key, occurrence, data in validated:
                raw = encode(data)
                digest = hashlib.sha256(raw.encode()).hexdigest()
                old = self.con.execute(
                    "SELECT * FROM events WHERE source=? AND "
                    "external_id=? AND occurrence_id=?",
                    (source, key, occurrence),
                ).fetchone()
                if old and old["raw_hash"] == digest:
                    result["unchanged"] += 1
                    continue
                if old:
                    event_id = old["id"]
                    self.con.execute(
                        "UPDATE events SET raw_json=?,raw_hash=?,"
                        "raw_revision=raw_revision+1,revision=revision+1,"
                        "review='approved' WHERE id=?",
                        (raw, digest, event_id),
                    )
                    approved = (
                        json.loads(old["approved_json"])
                        if old["approved_json"]
                        else None
                    )
                    result["changed"] += 1
                else:
                    event_id = uuid.uuid4().hex[:16]
                    self.con.execute(
                        "INSERT INTO events(id,source,external_id,occurrence_id,"
                        "raw_json,raw_hash,raw_revision,review,revision) "
                        "VALUES(?,?,?,?,?,?,1,'approved',1)",
                        (event_id, source, key, occurrence, raw, digest),
                    )
                    approved = None
                    result["new"] += 1
                self._apply(event_id, data, approved)
                self._audit(event_id, "import", actor)

        if self.con.in_transaction:
            apply_batch()
        else:
            with self.con:
                self.con.execute("BEGIN IMMEDIATE")
                apply_batch()
        return result

    def _apply(self, event_id: str, raw: dict, approved: dict | None):
        """The source version replaces the schedule one, keeping the secretary's notice and
        wording; wording goes stale by itself when the fields it describes change."""
        if "subject" not in raw:  # A bare source cancellation.
            if approved is not None:
                self._set_approved(event_id, {**approved, "status": "cancelled"})
            return
        kept = {
            k: approved[k] for k in ("notice", "display") if approved and k in approved
        }
        self._set_approved(event_id, normalize(raw | kept))

    def apply_pending(self, actor: str) -> int:
        """Imports staged before they applied directly; each is reported once like any import."""
        with self.con:
            self.con.execute("BEGIN IMMEDIATE")
            rows = self.con.execute(
                "SELECT id,raw_json,approved_json FROM events WHERE review='pending'"
            ).fetchall()
            for row in rows:
                self._apply(
                    row["id"],
                    json.loads(row["raw_json"]),
                    json.loads(row["approved_json"]) if row["approved_json"] else None,
                )
                self.con.execute(
                    "UPDATE events SET review='approved',revision=revision+1 WHERE id=?",
                    (row["id"],),
                )
                self._audit(row["id"], "import", actor)
        return len(rows)

    def mark(self, edition: str, started: str):
        """Record a briefing edition's sync: when it first started and when its latest sync finished."""
        with self.con:
            self.con.execute(
                "INSERT INTO editions(edition,at,synced) VALUES(?,?,?) ON CONFLICT(edition) "
                "DO UPDATE SET synced=excluded.synced",
                (edition, started, datetime.now(UTC).isoformat()),
            )

    def changes(self, edition: str) -> list[dict]:
        """Imported events that changed after the previous edition's sync: before and after schedule versions.
        The first edition reports its own sync."""
        if not self.con.execute(
            "SELECT 1 FROM sqlite_master WHERE name='editions'"
        ).fetchone():
            return []
        mine = self.con.execute(
            "SELECT at FROM editions WHERE edition=?", (edition,)
        ).fetchone()
        if mine is None:
            return []
        previous = self.con.execute(
            "SELECT synced FROM editions WHERE at<? ORDER BY at DESC LIMIT 1",
            (mine[0],),
        ).fetchone()
        out = []
        for row in self.con.execute(
            "SELECT event_id,MIN(revision) FROM history WHERE action='import' AND at>? "
            "GROUP BY event_id ORDER BY MIN(seq)",
            (previous[0] if previous else mine[0],),
        ).fetchall():
            before = self.con.execute(
                "SELECT snapshot FROM history WHERE event_id=? AND revision=?",
                (row[0], row[1] - 1),
            ).fetchone()
            item = self.get(row[0])
            out.append(
                {
                    "id": item["id"],
                    "source": item["source"],
                    "revision": item["revision"],
                    "before": json.loads(before[0])["approved"] if before else None,
                    "after": item["approved"],
                }
            )
        return out

    def change(
        self,
        event_id: str,
        action: str,
        expected: int,
        patch: dict | None = None,
        actor: str = "secretary",
    ) -> dict:
        if action not in ("update", "cancel"):
            raise ValueError("unknown event action")
        if patch is not None and (not isinstance(patch, dict) or set(patch) - FIELDS):
            raise ValueError("unsupported event patch")
        if patch and isinstance(patch.get("display"), dict):
            patch = {
                **patch,
                "display": {k: v for k, v in patch["display"].items() if k != "source"},
            }
        with self.con:
            self.con.execute("BEGIN IMMEDIATE")
            old = self.get(event_id)
            if old.get("projected"):
                raise ValueError(
                    "clarification_required: this annual occurrence is projected; confirm series scope before editing its source event"
                )
            if old["revision"] != expected:
                raise ValueError("event changed; read it again before writing")
            if old["approved"] is None:
                raise ValueError("this imported event has no schedule version to edit")
            if action == "cancel" and patch:
                raise ValueError("cancel does not accept event changes")
            data = normalize(
                old["approved"]
                | (patch or {})
                | ({"status": "cancelled"} if action == "cancel" else {})
            )
            self._set_approved(event_id, data)
            self.con.execute(
                "UPDATE events SET revision=revision+1 WHERE id=?", (event_id,)
            )
            self._audit(event_id, action, actor)
        return self.get(event_id)

    def query(
        self,
        start: datetime,
        end: datetime,
        source: str = "auto",
        no_custom: bool = False,
        limit: int = 100,
        offset: int = 0,
        details: bool = False,
    ) -> list[dict]:
        owned = not self.con.in_transaction
        if owned:
            self.con.execute("BEGIN")
        try:
            return self._query(start, end, source, no_custom, limit, offset, details)
        finally:
            if owned:
                self.con.rollback()

    def _query(self, start, end, source, no_custom, limit, offset, details):
        tz = start.tzinfo or datetime.now().astimezone().tzinfo
        try:
            start_local = start.astimezone(tz)
        except OverflowError:
            start_local = (datetime.min if start.year == 1 else datetime.max).replace(
                tzinfo=tz
            )
        try:
            end_local = end.astimezone(tz)
        except OverflowError:
            end_local = (datetime.max if end.year == 9999 else datetime.min).replace(
                tzinfo=tz
            )
        start_ts = start.timestamp()
        end_ts = end.timestamp()
        start_date = start_local.date().isoformat()
        end_date = end_local.date().isoformat()
        end_op = "<" if end_local.time() == time(0) else "<="
        # Stored all-day starts/ends use the event's saved timezone (up to 26h offset difference),
        # so pad by 2 days to keep SQLite's events_window index active without dropping matches.
        pad = 2 * 86400
        clauses = [
            "starts < ?",
            "ends > ?",
            f"((json_extract(approved_json, '$.all_day') IS NOT 1 AND starts < ? AND ends > ?) "
            f"OR (json_extract(approved_json, '$.all_day') = 1 "
            f"AND json_extract(approved_json, '$.start') {end_op} ? "
            f"AND json_extract(approved_json, '$.end') > ?))",
        ]
        params = [end_ts + pad, start_ts - pad, end_ts, start_ts, end_date, start_date]
        if source != "auto":
            clauses.append("source=?")
            params.append(source)
        if no_custom:
            clauses.append("source!='custom'")
        series_clauses = [
            "starts IS NOT NULL",
            "json_type(approved_json,'$.repeat')='object'",
        ]
        series_params = []
        if source != "auto":
            series_clauses.append("source=?")
            series_params.append(source)
        if no_custom:
            series_clauses.append("source!='custom'")
        series = self.con.execute(
            "SELECT id,source,revision,review,approved_json FROM events WHERE "
            + " AND ".join(series_clauses),
            series_params,
        ).fetchall()
        rows = self.con.execute(
            "SELECT id,source,revision,review,approved_json FROM events WHERE "
            + " AND ".join(clauses),
            params,
        )
        out = []
        for row in rows:
            data = json.loads(row["approved_json"])
            if not details:
                data = {
                    k: v
                    for k, v in data.items()
                    if k not in ("notes", "organizer") and v != ""
                }
            elif "notes" in data:
                # Schedule reads show concise preparation, never join boilerplate.
                # Originals and revisions stay readable through --show.
                cleaned = clean_preparation(data.get("notes", ""))
                if cleaned:
                    data["notes"] = cleaned
                else:
                    data.pop("notes", None)
            out.append(
                {
                    "id": row["id"],
                    "source": row["source"],
                    "revision": row["revision"],
                    **data,
                }
            )
        if series:
            prefixes = list({row["id"][:12] for row in series})
            prefix_counts = {}
            for i in range(0, len(prefixes), 500):
                chunk = prefixes[i : i + 500]
                placeholders = ",".join("?" for _ in chunk)
                for prefix, cnt in self.con.execute(
                    f"SELECT substr(id,1,12), COUNT(*) FROM events "
                    f"WHERE substr(id,1,12) IN ({placeholders}) "
                    f"AND json_type(approved_json,'$.repeat')='object' "
                    f"GROUP BY substr(id,1,12)",
                    chunk,
                ):
                    prefix_counts[prefix] = cnt
            prepared_series = []
            candidate_ids = []
            for row in series:
                data = normalize(json.loads(row["approved_json"]))
                first = max(
                    start_local.year, date.fromisoformat(data["repeat"]["start"]).year
                )
                last = end_local.year
                if limit >= 0:
                    last = min(last, first + limit + offset)
                original_year = date.fromisoformat(data["start"]).year
                for year in range(first, last + 1):
                    if year != original_year:
                        candidate_ids.append(format(year, "04x") + row["id"][:12])
                prepared_series.append((row, data, first, last))
            existing_ids = set()
            unique_candidates = list(dict.fromkeys(candidate_ids))
            for i in range(0, len(unique_candidates), 500):
                chunk = unique_candidates[i : i + 500]
                placeholders = ",".join("?" for _ in chunk)
                for (eid,) in self.con.execute(
                    f"SELECT id FROM events WHERE id IN ({placeholders})", chunk
                ):
                    existing_ids.add(eid)
            for row, data, first, last in prepared_series:
                pcount = prefix_counts.get(row["id"][:12], 0)
                for year in range(first, last + 1):
                    projected = self.annual_occurrence(
                        row,
                        year,
                        _data=data,
                        _prefix_count=pcount,
                        _existing_ids=existing_ids,
                    )
                    if not projected or projected["id"] == row["id"]:
                        continue  # The original approved occurrence was already queried.
                    value = projected["approved"]
                    begin, finish = endpoints(value, tz)
                    if begin >= end or finish <= start:
                        continue
                    if not details:
                        value = {
                            k: v
                            for k, v in value.items()
                            if k not in ("notes", "organizer") and v != ""
                        }
                    elif "notes" in value:
                        cleaned = clean_preparation(value.get("notes", ""))
                        if cleaned:
                            value["notes"] = cleaned
                        else:
                            value.pop("notes", None)
                    out.append(
                        {
                            "id": projected["id"],
                            "source": row["source"],
                            "revision": row["revision"],
                            **value,
                            "series_event_id": row["id"],
                            "projected": True,
                        }
                    )
        out.sort(key=lambda item: (endpoints(item, tz)[0].timestamp(), item["id"]))
        out = out[offset : offset + limit] if limit >= 0 else out[offset:]
        return out

    def history(self, event_id: str, limit: int = 20, offset: int = 0) -> list[dict]:
        item = self.get(event_id)
        event_id = item.get("series_event_id", event_id)
        rows = self.con.execute(
            "SELECT revision,action,actor,at,snapshot FROM history "
            "WHERE event_id=? ORDER BY revision DESC LIMIT ? OFFSET ?",
            (event_id, limit, offset),
        )
        return [{**dict(r), "snapshot": json.loads(r["snapshot"])} for r in rows]

    def stats(self) -> dict:
        row = self.con.execute(
            "SELECT COUNT(*) AS total, "
            "COUNT(CASE WHEN source='custom' AND starts IS NOT NULL THEN 1 END) AS custom, "
            "COUNT(CASE WHEN source!='custom' AND starts IS NOT NULL THEN 1 END) AS imported FROM events"
        ).fetchone()
        return dict(row)


def read_stats(path: str) -> dict:
    """Read the small summary without creating or migrating a database."""
    if not Path(path).is_file():
        return {"total": 0, "custom": 0, "imported": 0}
    store = CalendarStore.__new__(CalendarStore)
    store.con = sqlite3.connect(Path(path).resolve().as_uri() + "?mode=ro", uri=True)
    store.con.row_factory = sqlite3.Row
    try:
        return store.stats()
    finally:
        store.close()
