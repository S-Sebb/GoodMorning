#!/usr/bin/env python3
"""Collapse one account's legacy custom.sqlite into inbox.sqlite, preserving cu_* IDs and streaks (#477).

Run as the account's own service user with VAULT, the account's mounted vault (`/srv/goodmorning/live/<id>`), whose
`secretary/` is the runtime. Output is counts, paths and hashes only, never titles or record text.

migrate --dry-run     Planned counts and a fingerprint of the stores it reads; writes nothing.
migrate [--expect F]  With F, refuse unless the fingerprint still matches. Back up inbox.sqlite and custom.sqlite
                      (via SQLite .backup()) to VAULT/backups/custom-unify-477-<UTC>/, run verify-backup --restore-test,
                      copy custom_rules and custom_completions into tasks and task_occurrences in one BEGIN IMMEDIATE
                      transaction, rewrite when.custom_rule_id and follow_up='one-outstanding', verify counts and
                      weekly streak parity before COMMIT, then remove custom.sqlite.
restore BACKUP        Put every backed-up file back byte for byte, with its mode, owner and mtime, unless inbox.sqlite
                      (including committed WAL frames) changed after the migration.
verify-backup BACKUP  Check the backup against its manifest and SQLite integrity_check; --restore-test also restores it
                      into a scratch directory inside the backup, compares that with the manifest and deletes it.

    python deploy/migrate_custom_schedules.py --vault VAULT migrate [--dry-run | --expect F]
    python deploy/migrate_custom_schedules.py --vault VAULT restore|verify-backup BACKUP [--restore-test]
"""

import argparse
import hashlib
import json
import os
import shutil
import sqlite3
import stat
import sys
import tempfile
from datetime import UTC, datetime, timedelta
from datetime import date as Date
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.records import letters
from goodmorning.records.inbox_store import create_schema, encode
from goodmorning.records.task_store import (
    UNCHECKED,
    TaskStore,
    defaults,
    is_habit,
    occurrence_id,
    time_of_day,
    validate,
)
from goodmorning.runtime_files import runtime_lock

PREFIX = "custom-unify-477-"
WAIT = 5


class _TxInbox:
    """Minimal InboxStore shim exposing an already-open SQLite transaction to TaskStore/letters."""

    version = 2

    def __init__(self, db, directory):
        self.db = db
        self.directory = Path(directory)


def sha256(data):
    return hashlib.sha256(data).hexdigest() if data is not None else None


def file_sha256(path):
    return sha256(path.read_bytes()) if path.exists() else None


def atomic_bytes(path, data, mode):
    fd, temporary = tempfile.mkstemp(prefix=".gm-", dir=path.parent)
    try:
        with os.fdopen(fd, "wb") as stream:
            stream.write(data)
            stream.flush()
            os.fchmod(stream.fileno(), mode)
            os.fsync(stream.fileno())
        os.replace(temporary, path)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


def sync(directory):
    fd = os.open(directory, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def write_json(path, value):
    atomic_bytes(
        path, (json.dumps(value, indent=1, ensure_ascii=False) + "\n").encode(), 0o600
    )
    sync(path.parent)


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else None


def release():
    from goodmorning.web import release as notes

    return {
        "version": json.loads(notes.PATCH_NOTES.read_text())["notes"][0]["version"],
        "fingerprint": notes.VERSION,
    }


def xattrs(path):
    try:
        return sorted(os.listxattr(path, follow_symlinks=False))
    except OSError:
        return []


def check_metadata(paths):
    for path in paths:
        if path.is_symlink():
            raise ValueError(f"unsafe_path: {path.name} is a symlink; inspect it")
        info = path.lstat()
        if (info.st_uid, info.st_gid) != (os.geteuid(), os.getegid()):
            raise ValueError(
                "foreign_owner: a file to migrate is not owned by the account's service user and group; inspect it"
            )
        if xattrs(path):
            raise ValueError(
                "unsupported_metadata: a file to migrate has an ACL or other xattr; inspect it"
            )


def _open_readonly(path):
    """Open a SQLite DB read-only, including committed WAL frames when WAL mode is active."""
    conn = None
    try:
        conn = sqlite3.connect(
            path.resolve().as_uri() + "?mode=ro", uri=True, timeout=0
        )
        # Touch schema to catch WAL-without-shm read-only errors immediately.
        conn.execute("SELECT 1 FROM sqlite_master LIMIT 1").fetchone()
        return conn
    except sqlite3.OperationalError:
        if conn is not None:
            conn.close()
        conn = sqlite3.connect(str(path), timeout=0)
        try:
            conn.execute("PRAGMA query_only=ON")
        except Exception:
            conn.close()
            raise
        return conn


def sqlite_backup(source, destination):
    """Consistent SQLite snapshot using the online backup API (captures committed WAL frames)."""
    src = _open_readonly(source)
    try:
        fd = os.open(destination, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        os.close(fd)
        dst = sqlite3.connect(destination)
        try:
            src.backup(dst)
        finally:
            dst.close()
    finally:
        src.close()
    fd = os.open(destination, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def sqlite_snapshot_sha256(path):
    """SHA-256 of a consistent SQLite .backup() snapshot, including any committed WAL frames."""
    if not path.exists():
        return None
    with tempfile.TemporaryDirectory(prefix="gm-snap-") as tmp:
        snap = Path(tmp) / "snap.sqlite"
        sqlite_backup(path, snap)
        return sha256(snap.read_bytes())


def logical_state_digest(db):
    """Deterministic SHA-256 over all v2 inbox.sqlite table rows (journal-mode independent)."""
    digest = hashlib.sha256()
    for table, query in (
        (
            "entries",
            "SELECT seq,id,revision,kind,status,project,created_at,updated_at,raw,summary,context,questions,needs_review,reviewed_event,review_after FROM entries ORDER BY seq",
        ),
        (
            "events",
            "SELECT seq,entry_id,revision,action,created_at,session,detail,changes,request_key,fingerprint,receipt FROM events ORDER BY seq",
        ),
        (
            "tasks",
            "SELECT id,source_entry_id,revision,created_at,updated_at,data FROM tasks ORDER BY id",
        ),
        (
            "task_occurrences",
            "SELECT id,task_id,date,revision,status,detail FROM task_occurrences ORDER BY id",
        ),
        (
            "task_events",
            "SELECT seq,item_id,action,at,session,snapshot,request_key,fingerprint,receipt FROM task_events ORDER BY seq",
        ),
        (
            "event_drafts",
            "SELECT id,source_entry_id,revision,data FROM event_drafts ORDER BY id",
        ),
    ):
        digest.update(table.encode() + b"\0")
        for row in db.execute(query):
            digest.update(
                json.dumps(
                    list(row), ensure_ascii=False, separators=(",", ":")
                ).encode()
                + b"\n"
            )
    return digest.hexdigest()


def inbox_logical_digest(path):
    if not path.exists():
        return None
    conn = _open_readonly(path)
    try:
        if conn.execute("PRAGMA user_version").fetchone()[0] != 2:
            return None
        return logical_state_digest(conn)
    finally:
        conn.close()


def sqlite_integrity_ok(path):
    db = sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)
    try:
        rows = db.execute("PRAGMA integrity_check").fetchall()
        return rows == [("ok",)]
    finally:
        db.close()


def policy_to_repeat(policy):
    repeat = {k: v for k, v in policy.items() if k != "base"}
    if "weekdays" in repeat and isinstance(repeat["weekdays"], list):
        repeat["weekdays"] = sorted(repeat["weekdays"])
    return repeat


def rule_to_task_data(rule_data):
    repeat = policy_to_repeat(rule_data["policy"])
    tod = time_of_day(rule_data.get("time_of_day", ""))
    candidate = {
        **defaults(rule_data["title"]),
        "detail": rule_data.get("detail", ""),
        "timezone": rule_data["timezone"],
        "status": rule_data.get("status", "open"),
        "repeat": repeat,
        "habit": True,
        **({"time_of_day": tod} if tod else {}),
    }
    return validate(candidate)


def normalize_legacy_task(data):
    """Rewrite legacy when.custom_rule_id and follow_up='one-outstanding', preserving habit=False on chores."""
    when_rewritten = False
    follow_up_rewritten = False
    out = dict(data)
    when = out.get("when")
    if isinstance(when, dict) and "custom_rule_id" in when:
        when_rewritten = True
    if out.get("follow_up") == "one-outstanding":
        follow_up_rewritten = True
        if out.get("kind") in UNCHECKED or not (out.get("repeat") or {}).get(
            "interval_days"
        ):
            # Drop stale follow_up cleanly on non-action kinds or non-interval rows instead of aborting.
            out.pop("follow_up", None)
        else:
            out["repeat"] = {**out["repeat"], "miss_policy": "chase"}
            out.pop("follow_up", None)
            out.setdefault("habit", False)
    if not (when_rewritten or follow_up_rewritten):
        return out, False, False
    return validate(out), when_rewritten, follow_up_rewritten


def entry_id_for(rule_id):
    return (
        "ib_" + hashlib.sha256(("custom-migrate:" + rule_id).encode()).hexdigest()[:16]
    )


def inspect_plan(runtime):
    """Inspect inbox.sqlite and custom.sqlite read-only to compute counts and a fingerprint."""
    inbox_path = runtime / "inbox.sqlite"
    custom_path = runtime / "custom.sqlite"
    if inbox_path.is_symlink() or custom_path.is_symlink():
        raise ValueError("unsafe_path: store files must not be symlinks")

    counts = {
        "rules": 0,
        "skipped_rules": 0,
        "completions": 0,
        "when_rewrites": 0,
        "follow_up_rewrites": 0,
    }
    existing_task_ids = set()

    if inbox_path.exists():
        conn = _open_readonly(inbox_path)
        try:
            if conn.execute("PRAGMA user_version").fetchone()[0] != 2:
                raise ValueError(
                    "migration_required: inbox.sqlite must be schema v2 before migrating custom schedules"
                )
            for row_id, raw in conn.execute("SELECT id, data FROM tasks"):
                existing_task_ids.add(row_id)
                data = json.loads(raw)
                # Validate every legacy rewrite upfront so --dry-run catches schema issues before mutating.
                _, w_changed, f_changed = normalize_legacy_task(data)
                if w_changed:
                    counts["when_rewrites"] += 1
                if f_changed:
                    counts["follow_up_rewrites"] += 1
        finally:
            conn.close()

    if custom_path.exists():
        cdb = _open_readonly(custom_path)
        cdb.row_factory = sqlite3.Row
        try:
            for row in cdb.execute(
                "SELECT id, revision, created_at, updated_at, data FROM custom_rules ORDER BY rowid"
            ):
                rule_to_task_data(json.loads(row["data"]))
                if row["id"] in existing_task_ids:
                    counts["skipped_rules"] += 1
                else:
                    counts["rules"] += 1
            counts["completions"] = cdb.execute(
                "SELECT COUNT(*) FROM custom_completions"
            ).fetchone()[0]
        finally:
            cdb.close()

    has_work = (
        custom_path.exists()
        or counts["when_rewrites"] > 0
        or counts["follow_up_rewrites"] > 0
    )
    digest = hashlib.sha256(
        json.dumps(
            [
                sqlite_snapshot_sha256(inbox_path),
                sqlite_snapshot_sha256(custom_path),
                counts,
            ],
            sort_keys=True,
        ).encode()
    ).hexdigest()[:16]
    return has_work, counts, digest


def backup(vault, runtime, sources):
    folder = vault / "backups"
    folder.mkdir(mode=0o700, exist_ok=True)
    target = folder / (PREFIX + datetime.now(UTC).strftime("%Y%m%dT%H%M%S%fZ"))
    (target / "files").mkdir(mode=0o700, parents=True)
    files = []
    for path in sources:
        relative, info = path.relative_to(runtime), path.lstat()
        copy = target / "files" / relative
        sqlite_backup(path, copy)
        data = copy.read_bytes()
        entry = {
            "path": str(relative),
            "type": "file",
            "mode": stat.S_IMODE(info.st_mode),
            "uid": info.st_uid,
            "gid": info.st_gid,
            "mtime_ns": info.st_mtime_ns,
            "xattrs": xattrs(path),
            "size": len(data),
            "sha256": sha256(data),
            "source_sha256": file_sha256(path),
        }
        if relative.name == "inbox.sqlite":
            entry["logical_digest"] = inbox_logical_digest(copy)
        files.append(entry)
    sync(target / "files")
    write_json(
        target / "manifest.json",
        {
            "migration": 477,
            "created": datetime.now(UTC).isoformat(timespec="seconds"),
            "release": release(),
            "files": files,
            "complete": True,
        },
    )
    return target


def manifest(target):
    data = read_json(target / "manifest.json")
    if not data or data.get("complete") is not True or data.get("migration") != 477:
        raise ValueError(
            "backup_incomplete: the backup has no complete manifest; inspect it"
        )
    for entry in data["files"]:
        copy = target / "files" / entry["path"]
        if (
            copy.is_symlink()
            or not copy.is_file()
            or sha256(copy.read_bytes()) != entry["sha256"]
        ):
            raise ValueError(
                "backup_mismatch: a backed-up file differs from the manifest; inspect the backup"
            )
        if entry["path"].endswith(".sqlite") and not sqlite_integrity_ok(copy):
            raise ValueError(
                "backup_corrupt: a backed-up SQLite file failed integrity_check; inspect the backup"
            )
    return data


def put_back(target, data, runtime):
    groups = {os.getegid(), *os.getgroups()}
    if any(
        entry["uid"] != os.geteuid() or entry["gid"] not in groups
        for entry in data["files"]
    ):
        raise ValueError(
            "restore_owner: the backup records an owner this user cannot restore; nothing was written"
        )
    backed_names = {entry["path"] for entry in data["files"]}
    for name in ("inbox.sqlite", "custom.sqlite"):
        for suffix in ("-wal", "-shm"):
            sidecar = runtime / (name + suffix)
            if sidecar.exists():
                sidecar.unlink()
        if name not in backed_names and (runtime / name).exists():
            (runtime / name).unlink()
    for entry in data["files"]:
        path = runtime / entry["path"]
        atomic_bytes(
            path, (target / "files" / entry["path"]).read_bytes(), entry["mode"]
        )
        os.chown(path, entry["uid"], entry["gid"])
        os.utime(path, ns=(entry["mtime_ns"], entry["mtime_ns"]))
    sync(runtime)


def verify_backup(target, restore_test=False):
    data = manifest(target)
    result = {
        "mode": "verify-backup",
        "status": "verified",
        "files": len(data["files"]),
    }
    if not restore_test:
        return result
    scratch = Path(tempfile.mkdtemp(prefix="restore-test-", dir=target))
    try:
        put_back(target, data, scratch)
        for entry in data["files"]:
            path, info = scratch / entry["path"], (scratch / entry["path"]).lstat()
            same = (
                stat.S_IMODE(info.st_mode),
                info.st_uid,
                info.st_gid,
                info.st_mtime_ns,
            ) == (entry["mode"], entry["uid"], entry["gid"], entry["mtime_ns"])
            if (
                not same
                or sha256(path.read_bytes()) != entry["sha256"]
                or (entry["path"].endswith(".sqlite") and not sqlite_integrity_ok(path))
            ):
                raise ValueError(
                    "restore_mismatch: a test restore differs from the manifest; inspect the backup"
                )
    finally:
        shutil.rmtree(scratch)
    return {**result, "restore_test": "passed"}


def _custom_habits_for_week(custom_db, start, end):
    """Reference weekly count & streak calculation directly from custom.sqlite."""
    result = {}
    for row in custom_db.execute("SELECT id, data FROM custom_rules ORDER BY rowid"):
        title = json.loads(row["data"])["title"]
        days = [
            r[0]
            for r in custom_db.execute(
                "SELECT date FROM custom_completions WHERE rule_id=? AND status='done'",
                (row["id"],),
            )
        ]
        times = sum(start <= d <= end for d in days)
        if not times:
            continue
        weeks = {letters.week_of(d) for d in days}
        run, cursor = 0, Date.fromisoformat(start)
        while cursor.isoformat() in weeks:
            run, cursor = run + 1, cursor - timedelta(weeks=1)
        result[row["id"]] = (title, times, run)
    return result


def verify_parity(db, runtime, custom_db):
    """Verify every migrated custom rule, completion, and weekly streak inside the open transaction before COMMIT."""
    inbox = _TxInbox(db, runtime)
    store = TaskStore(inbox)

    if custom_db is not None:
        all_weeks = set()
        exact_rules = set()
        for row in custom_db.execute(
            "SELECT id, revision, data FROM custom_rules ORDER BY rowid"
        ):
            rule_id = row["id"]
            rule_data = json.loads(row["data"])
            task = store.show(rule_id)
            if (
                task["revision"] < row["revision"]
                or task["title"] != rule_data["title"]
                or task["status"] != rule_data.get("status", "open")
                or not is_habit(task)
            ):
                raise ValueError(
                    "verification_failed: migrated task does not match custom rule"
                )
            src_completions = {
                (r["date"], r["status"], r["detail"])
                for r in custom_db.execute(
                    "SELECT date, status, detail FROM custom_completions WHERE rule_id=?",
                    (rule_id,),
                )
            }
            dst_completions = {
                (r["date"], r["status"], r["detail"])
                for r in db.execute(
                    "SELECT date, status, detail FROM task_occurrences WHERE task_id=?",
                    (rule_id,),
                )
            }
            if not src_completions <= dst_completions:
                raise ValueError(
                    "verification_failed: migrated completions do not match custom_completions"
                )
            if src_completions == dst_completions:
                exact_rules.add(rule_id)
            for d, st, _ in src_completions:
                if st == "done":
                    all_weeks.add(letters.week_of(d))

        for week in sorted(all_weeks):
            end = (Date.fromisoformat(week) + timedelta(days=6)).isoformat()
            expected = _custom_habits_for_week(custom_db, week, end)
            actual_list = letters.habits(inbox, week, end, "en")
            for rule_id, (title, times, run) in expected.items():
                if rule_id in exact_rules:
                    if [title, times, run] not in actual_list:
                        raise ValueError(
                            "verification_failed: weekly streak parity mismatch"
                        )
                else:
                    # Idempotent rerun after newer completions were already added in inbox.sqlite.
                    if not any(
                        t == title and c >= times and r >= run
                        for t, c, r in actual_list
                    ):
                        raise ValueError(
                            "verification_failed: weekly streak parity mismatch"
                        )

    # Verify no leftover when.custom_rule_id or follow_up='one-outstanding'.
    for _, raw in db.execute("SELECT id, data FROM tasks"):
        data = json.loads(raw)
        if "custom_rule_id" in (data.get("when") or {}):
            raise ValueError(
                "verification_failed: unrewritten when.custom_rule_id remains"
            )
        if data.get("follow_up") == "one-outstanding":
            raise ValueError(
                "verification_failed: unrewritten follow_up='one-outstanding' remains"
            )


def migrate(vault, runtime, dry_run=False, expect=None):
    has_work, counts, found = inspect_plan(runtime)
    result = {
        "mode": "migrate",
        "counts": counts,
        "fingerprint": found,
    }
    if not has_work:
        return {**result, "status": "nothing_to_migrate"}
    if expect is not None and expect != found:
        raise ValueError(
            f"fingerprint_changed: the account changed since the dry run (now {found}); dry-run again"
        )
    if dry_run:
        return {**result, "status": "dry_run"}

    inbox_path = runtime / "inbox.sqlite"
    custom_path = runtime / "custom.sqlite"
    sources = [p for p in (inbox_path, custom_path) if p.exists()]
    check_metadata(sources)

    target = backup(vault, runtime, sources)
    verify_backup(target, restore_test=True)

    if not inbox_path.exists():
        # Caller already holds .inbox.lock; initialize schema directly without re-locking.
        fd = os.open(inbox_path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        os.close(fd)
        try:
            create_schema(inbox_path)
        except Exception:
            inbox_path.unlink(missing_ok=True)
            raise

    now = datetime.now(UTC).isoformat(timespec="seconds")
    migrated_rules = 0
    skipped_rules = 0
    migrated_completions = 0
    when_rewrites = 0
    follow_up_rewrites = 0

    custom_db = _open_readonly(custom_path) if custom_path.exists() else None
    if custom_db is not None:
        custom_db.row_factory = sqlite3.Row

    db = sqlite3.connect(inbox_path, isolation_level=None, timeout=0)
    db.row_factory = sqlite3.Row
    try:
        db.execute("PRAGMA foreign_keys=ON")
        version = db.execute("PRAGMA user_version").fetchone()[0]
        if version != 2:
            raise ValueError(
                "migration_required: inbox.sqlite must be schema v2 before migrating custom schedules"
            )
        db.execute("BEGIN IMMEDIATE")
        try:
            if custom_db is not None:
                for row in custom_db.execute(
                    "SELECT id, revision, created_at, updated_at, data FROM custom_rules ORDER BY rowid"
                ):
                    rule_id = row["id"]
                    rule_data = json.loads(row["data"])
                    if db.execute(
                        "SELECT 1 FROM tasks WHERE id=?", (rule_id,)
                    ).fetchone():
                        skipped_rules += 1
                    else:
                        entry_id = entry_id_for(rule_id)
                        title = rule_data["title"]
                        db.execute(
                            "INSERT OR IGNORE INTO entries("
                            "id, revision, kind, status, project, created_at, updated_at, "
                            "raw, summary, context, questions, needs_review, reviewed_event, review_after"
                            ") VALUES (?, 1, 'todo', 'confirmed', '', ?, ?, ?, ?, '', '[]', 0, 0, '')",
                            (
                                entry_id,
                                row["created_at"],
                                row["updated_at"],
                                title,
                                title[:280],
                            ),
                        )
                        task_data = rule_to_task_data(rule_data)
                        db.execute(
                            "INSERT INTO tasks(id, source_entry_id, revision, created_at, updated_at, data) "
                            "VALUES (?,?,?,?,?,?)",
                            (
                                rule_id,
                                entry_id,
                                row["revision"],
                                row["created_at"],
                                row["updated_at"],
                                encode(task_data),
                            ),
                        )
                        migrated_rules += 1

                for comp in custom_db.execute(
                    "SELECT rule_id, date, revision, status, detail FROM custom_completions ORDER BY rowid"
                ):
                    occ_id = occurrence_id(comp["rule_id"], comp["date"])
                    cursor = db.execute(
                        "INSERT INTO task_occurrences(id, task_id, date, revision, status, detail) "
                        "VALUES (?,?,?,?,?,?) ON CONFLICT(task_id, date) DO NOTHING",
                        (
                            occ_id,
                            comp["rule_id"],
                            comp["date"],
                            comp["revision"],
                            comp["status"],
                            comp["detail"],
                        ),
                    )
                    if cursor.rowcount:
                        migrated_completions += 1

            # Rewrite legacy when.custom_rule_id and follow_up='one-outstanding'.
            for row in db.execute(
                "SELECT id, revision, data FROM tasks ORDER BY rowid"
            ).fetchall():
                data = json.loads(row["data"])
                normalized, w_changed, f_changed = normalize_legacy_task(data)
                if w_changed:
                    when_rewrites += 1
                if f_changed:
                    follow_up_rewrites += 1
                if w_changed or f_changed:
                    db.execute(
                        "UPDATE tasks SET revision=revision+1, updated_at=?, data=? WHERE id=?",
                        (now, encode(normalized), row["id"]),
                    )

            actual_counts = {
                "rules": migrated_rules,
                "skipped_rules": skipped_rules,
                "completions": migrated_completions,
                "when_rewrites": when_rewrites,
                "follow_up_rewrites": follow_up_rewrites,
            }
            audit_key = "migration:custom-477:" + found
            audit_digest = hashlib.sha256(
                encode([actual_counts, found]).encode()
            ).hexdigest()
            audit_receipt = {
                "saved": True,
                "migration": 477,
                "counts": actual_counts,
            }
            db.execute(
                "INSERT INTO task_events(item_id, action, at, session, snapshot, request_key, fingerprint, receipt) "
                "VALUES (?,?,?,?,?,?,?,?) ON CONFLICT(request_key) DO NOTHING",
                (
                    "migration:custom-477",
                    "migrate-custom",
                    now,
                    "migration:477",
                    encode(actual_counts),
                    audit_key,
                    audit_digest,
                    encode(audit_receipt),
                ),
            )

            # Verify full parity inside the open transaction so any failure rolls back cleanly.
            verify_parity(db, runtime, custom_db)

            # Write durable pre-commit marker with exact logical digest so a crash right after COMMIT stays restorable.
            post_logical_digest = logical_state_digest(db)
            write_json(
                target / "committing.json",
                {
                    "at": now,
                    "counts": actual_counts,
                    "audit_key": audit_key,
                    "logical_digest": post_logical_digest,
                },
            )
            db.execute("COMMIT")
        except Exception:
            db.execute("ROLLBACK")
            raise
    finally:
        db.close()
        if custom_db is not None:
            custom_db.close()

    # Record post-commit consistent snapshot hash (captures WAL frames too) before removing custom.sqlite.
    post_snapshot = sqlite_snapshot_sha256(inbox_path)
    write_json(
        target / "committed.json",
        {
            "at": now,
            "inbox_snapshot_sha256": post_snapshot,
            "logical_digest": post_logical_digest,
        },
    )

    if custom_path.exists():
        custom_path.unlink()
    for suffix in ("-wal", "-shm"):
        sidecar = runtime / ("custom.sqlite" + suffix)
        if sidecar.exists():
            sidecar.unlink()
    sync(runtime)

    write_json(
        target / "done.json",
        {
            "at": now,
            "counts": actual_counts,
            "inbox_sha256": file_sha256(inbox_path),
            "inbox_snapshot_sha256": post_snapshot,
            "logical_digest": post_logical_digest,
        },
    )
    return {
        "mode": "migrate",
        "status": "migrated",
        "counts": actual_counts,
        "fingerprint": found,
        "backup": str(target),
        "verified": True,
    }


def restore(vault, runtime, target):
    data = manifest(target)
    if (target / "restored.json").exists():
        return {
            "mode": "restore",
            "status": "already_restored",
            "backup": str(target),
        }
    inbox_path = runtime / "inbox.sqlite"
    done = read_json(target / "done.json")
    committed = read_json(target / "committed.json")
    committing = read_json(target / "committing.json")
    backed_inbox = next(
        (entry for entry in data["files"] if entry["path"] == "inbox.sqlite"), None
    )

    # Compare via consistent SQLite snapshot + logical digest so committed WAL frames are never missed.
    current_snapshot = sqlite_snapshot_sha256(inbox_path)
    current_logical = inbox_logical_digest(inbox_path)
    allowed_snapshots = {
        backed_inbox["sha256"] if backed_inbox else None,
        *(
            [committed["inbox_snapshot_sha256"]]
            if committed and "inbox_snapshot_sha256" in committed
            else []
        ),
        *(
            [done["inbox_snapshot_sha256"]]
            if done and "inbox_snapshot_sha256" in done
            else []
        ),
    }
    allowed_logical = {
        *(
            [backed_inbox["logical_digest"]]
            if backed_inbox and backed_inbox.get("logical_digest")
            else []
        ),
        *(
            [committing["logical_digest"]]
            if committing and committing.get("logical_digest")
            else []
        ),
        *(
            [committed["logical_digest"]]
            if committed and committed.get("logical_digest")
            else []
        ),
        *([done["logical_digest"]] if done and done.get("logical_digest") else []),
    }
    if current_snapshot not in allowed_snapshots and (
        current_logical is None or current_logical not in allowed_logical
    ):
        raise ValueError(
            "inbox_changed: inbox.sqlite changed after the migration; restoring would lose newer writes; inspect it"
        )
    put_back(target, data, runtime)
    write_json(
        target / "restored.json",
        {"at": datetime.now(UTC).isoformat(timespec="seconds")},
    )
    return {
        "mode": "restore",
        "status": "restored",
        "files": len(data["files"]),
    }


def owned_directory(path, missing, allow_root):
    try:
        info = path.lstat()
    except FileNotFoundError:
        raise ValueError(f"{missing}: {path} does not exist; check --vault") from None
    except PermissionError:
        return False
    if not stat.S_ISDIR(info.st_mode):
        raise ValueError(f"unsafe_path: {path} is not a directory")
    return info.st_uid == os.geteuid() and (info.st_uid != 0 or allow_root)


def main(argv=None, *, allow_root=False):
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--vault", required=True)
    parser.add_argument("mode", choices=("migrate", "restore", "verify-backup"))
    parser.add_argument("backup", nargs="?")
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--expect")
    parser.add_argument("--restore-test", action="store_true")
    args = parser.parse_args(argv)
    if (args.backup is None) != (args.mode == "migrate"):
        parser.error("restore and verify-backup take BACKUP; migrate does not")
    os.umask(0o077)
    vault = Path(os.path.abspath(args.vault))
    runtime = vault / "secretary"
    try:
        if not owned_directory(vault, "no_vault", allow_root) or not owned_directory(
            runtime, "no_runtime_dir", allow_root
        ):
            print(
                json.dumps(
                    {
                        "error": "wrong_user",
                        "next": "run as the account's own service user",
                    }
                )
            )
            return 1
        if not os.access(runtime, os.R_OK | os.W_OK | os.X_OK):
            raise ValueError(
                "runtime_unreadable: the runtime directory is not usable by this user; inspect its mode"
            )
        target = Path(os.path.abspath(args.backup)) if args.backup else None
        if target and (
            target.parent != vault / "backups"
            or not target.name.startswith(PREFIX)
            or target.is_symlink()
        ):
            raise ValueError(
                f"invalid_input: BACKUP is a {PREFIX}* directory in {vault / 'backups'}"
            )
        if args.mode == "verify-backup":
            result = verify_backup(target, args.restore_test)
        elif not (runtime / "profile.md").exists():
            result = {"mode": args.mode, "status": "no_runtime"}
        elif args.dry_run:
            result = migrate(vault, runtime, True, args.expect)
        else:
            with (
                runtime_lock(runtime, ".inbox.lock", WAIT),
                runtime_lock(runtime, ".custom.lock", WAIT),
            ):
                result = (
                    migrate(vault, runtime, expect=args.expect)
                    if args.mode == "migrate"
                    else restore(vault, runtime, target)
                )
    except (ValueError, OSError, sqlite3.Error) as error:
        message = (
            str(error)
            if isinstance(error, ValueError)
            else f"storage_error: {type(error).__name__}; preserve the files and inspect"
        )
        print(json.dumps({"error": message.split(":", 1)[0], "next": message}))
        return 1
    print(json.dumps(result))
    return 0


if __name__ == "__main__":
    sys.exit(main())
