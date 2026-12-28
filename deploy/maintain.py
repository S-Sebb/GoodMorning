"""GoodMorning's hooks for the server's daily maintenance routine, run as root.

hold    Pause the website, wait up to 20 minutes for idle, then hold every account. Exits 75 without
        a hold if a hold already exists, the website is already paused or an account stays busy.
gc      Only while held: run safe disk and SQLite maintenance (browser-images retention & object GC,
        old job/transient pruning, stale auth session/attempt cleanup, and periodic SQLite VACUUM).
python  Only while held: install GoodMorning Python patch updates. Exits 10 if the version changed,
        so the server reboots.
finish  Release the hold and resume the website. Safe to repeat; the boot unit runs it after a reboot.
status  Show the hold, if any.

Every step logs to the journal.
"""

import json
import os
import re
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time
import traceback
from datetime import date as Date
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import urlopen

sys.path.insert(0, str(Path(__file__).resolve().parent))
import deploy_native as native

STATE = Path("/var/lib/goodmorning-maintenance")
HOLD = STATE / "hold.json"
VACUUM_STATE = STATE / "last-vacuum.json"
BY = "daily maintenance"
IDLE_WAIT = 20 * 60
READY_TIMEOUT = 10 * 60
UV_PYTHON = {"UV_PYTHON_INSTALL_DIR": "/opt/goodmorning/uv/python"}
# EX_TEMPFAIL: no hold, so the server updates without restarting GoodMorning.
NOT_HELD = 75
PYTHON_CHANGED = 10

IMAGE_RETENTION_DAYS = 30
JOB_RETENTION_DAYS = 14
VACUUM_INTERVAL_SECONDS = 7 * 24 * 60 * 60
AUTH_IDLE_SECONDS = 1800
AUTH_ATTEMPT_WINDOW = 900
_DATE_DIR_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
_OBJECT_FILE_RE = re.compile(r"^[0-9a-f]{64}\.webp$")
_JOB_TRANSIENT_RE = re.compile(
    r"^([0-9a-f]{32})\.(?:context(?:-r\d+)?|preview|draft|weather)\.json$"
)


def log(message):
    print(message, flush=True)


def step(name, action):
    try:
        action()
        log(f"{name}: ok")
        return True
    except Exception:
        log(f"{name}: failed\n{traceback.format_exc()}")
        return False


def _atomic_write_json(target, payload, mode=0o600):
    """Write JSON atomically via mkstemp in target's directory, fsync, os.replace, and dir fsync."""
    target.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    data = json.dumps(payload, separators=(",", ":")) + "\n"
    fd, tmp_name = tempfile.mkstemp(
        prefix=f".{target.name}.", suffix=".tmp", dir=target.parent
    )
    tmp = Path(tmp_name)
    replaced = False
    try:
        os.fchmod(fd, mode)
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            fd = -1
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp, target)
        replaced = True
        dir_fd = os.open(target.parent, os.O_RDONLY)
        try:
            os.fsync(dir_fd)
        finally:
            os.close(dir_fd)
    finally:
        if fd >= 0:
            os.close(fd)
        if not replaced:
            tmp.unlink(missing_ok=True)


def write_hold(payload):
    """Persist HOLD atomically so a sudden crash or reboot never leaves a truncated hold file."""
    _atomic_write_json(HOLD, payload, mode=0o600)


def gc_browser_images(runtime, *, retention_days=IMAGE_RETENTION_DAYS, today=None):
    """Prune expired browser-images/<YYYY-MM-DD> directories and unreferenced objects/*.webp."""
    report = {
        "dirs_removed": 0,
        "objects_removed": 0,
        "catalog_pruned": 0,
        "skipped_sweep": False,
    }
    root = Path(runtime) / "browser-images"
    if not root.exists() or root.is_symlink() or not root.is_dir():
        return report
    today_date = (
        Date.today()
        if today is None
        else (Date.fromisoformat(today) if isinstance(today, str) else today)
    )
    remaining_date_dirs = []
    for entry in sorted(root.iterdir()):
        if entry.is_symlink() or not entry.is_dir():
            continue
        if not _DATE_DIR_RE.fullmatch(entry.name):
            continue
        try:
            dir_date = Date.fromisoformat(entry.name)
        except ValueError:
            continue
        if (today_date - dir_date).days > retention_days:
            shutil.rmtree(entry)
            report["dirs_removed"] += 1
        else:
            remaining_date_dirs.append(entry)

    objects_dir = root / "objects"
    if not objects_dir.exists() or objects_dir.is_symlink() or not objects_dir.is_dir():
        return report

    referenced = set()
    for date_dir in remaining_date_dirs:
        manifest = date_dir / "manifest.json"
        if not manifest.exists():
            continue
        if manifest.is_symlink() or not manifest.is_file():
            report["skipped_sweep"] = True
            return report
        try:
            entries = json.loads(manifest.read_text(encoding="utf-8"))
        except (OSError, ValueError, UnicodeError):
            report["skipped_sweep"] = True
            return report
        if not isinstance(entries, dict):
            report["skipped_sweep"] = True
            return report
        for entry in entries.values():
            if not isinstance(entry, dict) or entry.get("status") != "cached":
                continue
            digest = entry.get("sha256")
            filename = entry.get("file")
            if (
                isinstance(digest, str)
                and len(digest) == 64
                and isinstance(filename, str)
                and filename == digest + ".webp"
                and _OBJECT_FILE_RE.fullmatch(filename)
            ):
                referenced.add(filename)

    for obj in sorted(objects_dir.iterdir()):
        if obj.is_symlink() or not obj.is_file():
            continue
        if not _OBJECT_FILE_RE.fullmatch(obj.name):
            continue
        if obj.name not in referenced:
            obj.unlink()
            report["objects_removed"] += 1

    catalog = objects_dir / "catalog.sqlite"
    if catalog.exists() and not catalog.is_symlink() and catalog.is_file():
        con = sqlite3.connect(str(catalog), timeout=15)
        try:
            with con:
                rows = con.execute("SELECT url, entry FROM previews").fetchall()
                stale_urls = []
                for url, raw in rows:
                    try:
                        parsed = json.loads(raw)
                    except (TypeError, ValueError):
                        continue
                    fname = parsed.get("file") if isinstance(parsed, dict) else None
                    if isinstance(fname, str) and fname not in referenced:
                        stale_urls.append((url,))
                if stale_urls:
                    con.executemany("DELETE FROM previews WHERE url=?", stale_urls)
                    report["catalog_pruned"] = len(stale_urls)
        except sqlite3.Error:
            pass
        finally:
            con.close()
    return report


def gc_jobs_and_transients(
    runtime, *, older_than_days=JOB_RETENTION_DAYS, today=None, now=None
):
    """Prune old terminal jobs via session_inventory patterns and remove orphaned old transients."""
    report = {"pruned_jobs": 0, "transients_removed": 0, "orphans_removed": 0}
    runtime = Path(runtime)
    job_dir = runtime / "browser-jobs"
    if not job_dir.exists() or job_dir.is_symlink() or not job_dir.is_dir():
        return report
    today_iso = (
        Date.today().isoformat()
        if today is None
        else (today.isoformat() if isinstance(today, Date) else str(today))
    )
    now_ts = time.time() if now is None else now

    # Ensure release src is importable when invoked standalone on the host.
    src_dir = native.CURRENT / "src"
    if src_dir.is_dir() and str(src_dir) not in sys.path:
        sys.path.insert(0, str(src_dir))
    from goodmorning.web import session_inventory

    registry = job_dir / "jobs.json"
    if registry.exists():
        pruned = session_inventory.prune_jobs(
            runtime, older_than_days=older_than_days, today=today_iso, apply=True
        )
        report["pruned_jobs"] = len(pruned["pruned"])
        report["transients_removed"] = pruned["transients_removed"]

    # Sweep orphaned transient files whose job ID is absent from jobs.json and older than window.
    active_ids = set()
    if registry.exists() and not registry.is_symlink():
        try:
            jobs = json.loads(registry.read_text(encoding="utf-8"))
            if isinstance(jobs, dict):
                active_ids = {
                    job.get("id")
                    for job in jobs.values()
                    if isinstance(job, dict) and isinstance(job.get("id"), str)
                }
        except (OSError, ValueError):
            return report
    cutoff = now_ts - older_than_days * 86400
    for entry in sorted(job_dir.iterdir()):
        if entry.is_symlink() or not entry.is_file():
            continue
        match = _JOB_TRANSIENT_RE.fullmatch(entry.name)
        if not match or match.group(1) in active_ids:
            continue
        try:
            if entry.stat().st_mtime < cutoff:
                entry.unlink()
                report["orphans_removed"] += 1
        except OSError:
            continue
    return report


def gc_auth_db(store, *, now=None):
    """Delete expired auth sessions and stale rate-limit attempt rows from accounts.sqlite."""
    now_ts = time.time() if now is None else now
    with store.db() as db:
        db.execute("BEGIN IMMEDIATE")
        sessions_cur = db.execute(
            "DELETE FROM sessions WHERE expires<=? OR (remembered=0 AND touched<=?)",
            (now_ts, now_ts - AUTH_IDLE_SECONDS),
        )
        attempts_cur = db.execute(
            "DELETE FROM attempts WHERE started<?",
            (now_ts - AUTH_ATTEMPT_WINDOW,),
        )
        return {
            "sessions_removed": sessions_cur.rowcount,
            "attempts_removed": attempts_cur.rowcount,
        }


def _vacuum_sqlite(path):
    """Run SQLite VACUUM safely on a regular, non-symlink database file."""
    path = Path(path)
    if not path.exists() or path.is_symlink() or not path.is_file():
        return False
    con = sqlite3.connect(str(path), timeout=30, isolation_level=None)
    try:
        con.execute("PRAGMA busy_timeout=30000")
        con.execute("VACUUM")
        return True
    finally:
        con.close()


def _should_vacuum(now_ts, *, interval_seconds=VACUUM_INTERVAL_SECONDS, force=False):
    if force:
        return True
    if not VACUUM_STATE.exists() or VACUUM_STATE.is_symlink():
        return True
    try:
        last = json.loads(VACUUM_STATE.read_text(encoding="utf-8")).get("last_vacuum")
        return not isinstance(last, (int, float)) or (now_ts - last) >= interval_seconds
    except (OSError, ValueError):
        return True


def run_gc(
    identifiers,
    store,
    *,
    base=None,
    today=None,
    now=None,
    force_vacuum=False,
):
    """Run safe maintenance GC across accounts.sqlite and each provisioned account runtime."""
    base_dir = native.BASE if base is None else Path(base)
    now_ts = time.time() if now is None else now
    summary = {"auth": None, "accounts": {}, "vacuumed": []}

    if hasattr(store, "db"):
        summary["auth"] = gc_auth_db(store, now=now_ts)

    sqlite_targets = []
    if hasattr(store, "path"):
        sqlite_targets.append(Path(store.path))

    for identifier in identifiers:
        runtime = base_dir / identifier / "secretary"
        if not runtime.is_dir() or runtime.is_symlink():
            continue
        img_report = gc_browser_images(runtime, today=today)
        job_report = gc_jobs_and_transients(runtime, today=today, now=now_ts)
        summary["accounts"][identifier] = {
            "images": img_report,
            "jobs": job_report,
        }
        for rel in (
            "calendar.sqlite",
            "inbox.sqlite",
            "browser-images/objects/catalog.sqlite",
        ):
            candidate = runtime / rel
            if candidate.is_file() and not candidate.is_symlink():
                sqlite_targets.append(candidate)

    if sqlite_targets and _should_vacuum(now_ts, force=force_vacuum):
        for db_path in sqlite_targets:
            if _vacuum_sqlite(db_path):
                summary["vacuumed"].append(str(db_path))
        if STATE.exists() or HOLD.exists():
            _atomic_write_json(VACUUM_STATE, {"last_vacuum": now_ts}, mode=0o600)
    return summary


def clients():
    identifiers, _ = native.provisioned()
    store, gateway, _, bridges = native.live_clients(native.CURRENT, identifiers)
    from goodmorning.security import maintenance as pause

    return identifiers, store, gateway, bridges, pause


def resume(store, pause):
    """Lift only this routine's own pause, never a deployment's or an incident's."""
    if (pause.get_state(store) or {}).get("by") == BY:
        pause.set_state(store, False)
        log("Website resumed")


def hold():
    if HOLD.exists():
        log(
            'Not held: an earlier hold has not finished; run "maintain.py finish" or inspect'
        )
        return NOT_HELD
    identifiers, store, gateway, bridges, pause = clients()
    if pause.get_state(store):
        log("Not held: the website was already paused (deployment or incident)")
        return NOT_HELD
    ticket = {"maintenance": time.strftime("%Y-%m-%d")}
    pause.set_state(store, True, reason="daily server maintenance", by=BY)
    log(
        f"Website paused; waiting up to {IDLE_WAIT // 60} minutes for {len(identifiers)} accounts to be idle"
    )
    try:
        busy = native.wait_idle(
            lambda: native.check_idle(store, bridges, ticket), IDLE_WAIT
        )
        if not busy:
            try:
                native.reserve(store, ticket)
            except native.Busy as error:
                busy = str(error)
        if not busy:
            write_hold({"ticket": ticket, "paused": time.time()})
            step("maintenance gc", lambda: run_gc(identifiers, store))
            log("Held: every account is idle")
            return 0
    except BaseException:
        gateway.clear_ticket(ticket)
        resume(store, pause)
        raise
    # Busy users keep working; the server updates without restarts.
    log(f"Not held: {busy}")
    resume(store, pause)
    return NOT_HELD


def gc():
    if not HOLD.exists():
        raise SystemExit('No hold: run "maintain.py hold" first')
    identifiers, store, _, _, _ = clients()
    summary = run_gc(identifiers, store)
    log("gc: " + json.dumps(summary, separators=(",", ":")))
    return 0


def python_version():
    return subprocess.run(
        [native.PYTHON, "--version"], capture_output=True, text=True, timeout=30
    ).stdout.split()[-1]


def python():
    if not HOLD.exists():
        raise SystemExit('No hold: run "maintain.py hold" first')
    before = python_version()
    subprocess.run(
        ["uv", "python", "upgrade", "3.14"],
        check=True,
        timeout=10 * 60,
        env=dict(os.environ, **UV_PYTHON),
    )
    after = python_version()
    log(f"GoodMorning Python {before} -> {after}")
    return PYTHON_CHANGED if after != before else 0


def wait_ready(identifiers):
    # Engines start on their socket's first connection, so probing them would wake every account at once.
    units = ["goodmorning-gateway.service"] + [
        unit
        for i in identifiers
        for unit in (
            f"goodmorning-account@{i}.socket",
            f"goodmorning-viewer@{i}.service",
        )
    ]
    deadline = time.monotonic() + READY_TIMEOUT
    while True:
        try:
            for unit in units:
                native.command(["systemctl", "is-active", "--quiet", unit], timeout=10)
            return
        except Exception:
            if time.monotonic() >= deadline:
                raise
            time.sleep(5)


def public_login():
    try:
        response = urlopen("https://" + native.HOST + "/login", timeout=15)
    except HTTPError as error:
        response = error
    with response:
        assert response.status == 200, f"/login returned {response.status}"


def finish():
    """Release the hold, after a reboot or when the server routine is done."""
    if not HOLD.exists():
        return 0
    held = json.loads(HOLD.read_text())
    identifiers, store, gateway, _, pause = clients()
    # Resume even if an account is not ready: the pause would block every account, not only the broken one.
    ready = step("services ready", lambda: wait_ready(identifiers))
    gateway.clear_ticket(held["ticket"])
    resume(store, pause)
    HOLD.unlink()
    log(f"Website paused for {round(time.time() - held['paused'])}s")
    login = step("public login page", public_login)
    return 0 if ready and login else 1


def status():
    print(HOLD.read_text() if HOLD.exists() else "No hold")
    return 0


def main(argv):
    assert os.geteuid() == 0, "Run as root"
    sys.dont_write_bytecode = True
    # A stopping unit sends SIGTERM; exit through the cleanup above.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("Stopped by SIGTERM"))
    commands = {
        "hold": hold,
        "gc": gc,
        "python": python,
        "finish": finish,
        "status": status,
    }
    if len(argv) != 1 or argv[0] not in commands:
        raise SystemExit(__doc__)
    return commands[argv[0]]()


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
