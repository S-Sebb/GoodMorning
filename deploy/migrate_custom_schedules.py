#!/usr/bin/env python3
"""Collapse one account's legacy custom.sqlite into inbox.sqlite, preserving cu_* IDs and streaks (#477).

Run as the account's own service user with VAULT, the account's mounted vault (`/srv/goodmorning/live/<id>`), whose
`secretary/` is the runtime. Output is counts, paths and hashes only, never titles or record text.

migrate --dry-run     Planned counts and a fingerprint of the stores it reads; writes nothing.
migrate [--expect F]  With F, refuse unless the fingerprint still matches. Back up inbox.sqlite and custom.sqlite
                      (via SQLite .backup()) to VAULT/backups/custom-unify-477-<UTC>/, run verify-backup --restore-test,
                      copy custom_rules and custom_completions into tasks and task_occurrences in one BEGIN IMMEDIATE
                      transaction, rewrite when.custom_rule_id and follow_up='one-outstanding', verify counts and
                      weekly streak parity, then remove custom.sqlite.
restore BACKUP        Put every backed-up file back byte for byte, with its mode, owner and mtime, unless inbox.sqlite
                      changed after the migration.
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
from goodmorning.records.inbox_store import InboxStore, encode, initialize
from goodmorning.records.task_store import (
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


def sqlite_backup(source, destination):
    """Consistent SQLite snapshot using the online backup API."""
    src = sqlite3.connect(source.resolve().as_uri() + "?mode=ro", uri=True)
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
        inbox = InboxStore(runtime, write=False)
        try:
            if inbox.version != 2:
                raise ValueError(
                    "migration_required: inbox.sqlite must be schema v2 before migrating custom schedules"
                )
            for row_id, raw in inbox.db.execute("SELECT id, data FROM tasks"):
                existing_task_ids.add(row_id)
                data = json.loads(raw)
                when = data.get("when") or {}
                if "custom_rule_id" in when:
                    counts["when_rewrites"] += 1
                if data.get("follow_up") == "one-outstanding":
                    counts["follow_up_rewrites"] += 1
        finally:
            inbox.close()

    if custom_path.exists():
        cdb = sqlite3.connect(custom_path.resolve().as_uri() + "?mode=ro", uri=True)
        cdb.row_factory = sqlite3.Row
        try:
            for row in cdb.execute(
                "SELECT id, revision, created_at, updated_at, data FROM custom_rules ORDER BY rowid"
            ):
                # Validate each rule up front so dry-run catches malformed rows before mutating.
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
                file_sha256(inbox_path),
                file_sha256(custom_path),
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


def verify_parity(runtime, custom_backup_path):
    """Verify every migrated custom rule, completion, and weekly streak matches custom.sqlite."""
    cdb = sqlite3.connect(custom_backup_path.resolve().as_uri() + "?mode=ro", uri=True)
    cdb.row_factory = sqlite3.Row
    inbox = InboxStore(runtime, write=False)
    try:
        store = TaskStore(inbox)
        all_weeks = set()
        exact_rules = set()
        for row in cdb.execute(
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
                for r in cdb.execute(
                    "SELECT date, status, detail FROM custom_completions WHERE rule_id=?",
                    (rule_id,),
                )
            }
            dst_completions = {
                (r["date"], r["status"], r["detail"])
                for r in inbox.db.execute(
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

        # Verify weekly streak parity for every week with completions.
        for week in sorted(all_weeks):
            end = (Date.fromisoformat(week) + timedelta(days=6)).isoformat()
            expected = _custom_habits_for_week(cdb, week, end)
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
        for _, raw in inbox.db.execute("SELECT id, data FROM tasks"):
            data = json.loads(raw)
            if "custom_rule_id" in (data.get("when") or {}):
                raise ValueError(
                    "verification_failed: unrewritten when.custom_rule_id remains"
                )
            if data.get("follow_up") == "one-outstanding":
                raise ValueError(
                    "verification_failed: unrewritten follow_up='one-outstanding' remains"
                )
    finally:
        cdb.close()
        inbox.close()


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
        initialize(runtime)

    now = datetime.now(UTC).isoformat(timespec="seconds")
    migrated_rules = 0
    skipped_rules = 0
    migrated_completions = 0
    when_rewrites = 0
    follow_up_rewrites = 0

    custom_db = (
        sqlite3.connect(custom_path.resolve().as_uri() + "?mode=ro", uri=True)
        if custom_path.exists()
        else None
    )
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
                changed = False
                when = data.get("when")
                if isinstance(when, dict) and "custom_rule_id" in when:
                    when_rewrites += 1
                    changed = True
                if data.get("follow_up") == "one-outstanding":
                    follow_up_rewrites += 1
                    changed = True
                if changed:
                    normalized = validate(data)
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
            db.execute("COMMIT")
        except Exception:
            db.execute("ROLLBACK")
            raise
    finally:
        db.close()
        if custom_db is not None:
            custom_db.close()

    # Verify full parity against the backed-up custom.sqlite before removing the live custom.sqlite.
    custom_backup = target / "files" / "custom.sqlite"
    if custom_backup.exists():
        verify_parity(runtime, custom_backup)
    else:
        # Even without custom.sqlite, verify no legacy fields remain.
        inbox = InboxStore(runtime, write=False)
        try:
            for _, raw in inbox.db.execute("SELECT id, data FROM tasks"):
                data = json.loads(raw)
                if (
                    "custom_rule_id" in (data.get("when") or {})
                    or data.get("follow_up") == "one-outstanding"
                ):
                    raise ValueError(
                        "verification_failed: legacy fields remain after migration"
                    )
        finally:
            inbox.close()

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
    done = read_json(target / "done.json")
    backed_inbox = next(
        (entry for entry in data["files"] if entry["path"] == "inbox.sqlite"), None
    )
    allowed_inbox = {
        backed_inbox["sha256"] if backed_inbox else None,
        backed_inbox.get("source_sha256") if backed_inbox else None,
        *([done["inbox_sha256"]] if done and "inbox_sha256" in done else []),
    }
    if file_sha256(runtime / "inbox.sqlite") not in allowed_inbox:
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
