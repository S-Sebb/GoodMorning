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
import stat as stat_mod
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
_ACCOUNT_ID_RE = re.compile(r"^[0-9a-f]{32}$")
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


def _ensure_src_path():
    src_dir = native.CURRENT / "src"
    if src_dir.is_dir() and str(src_dir) not in sys.path:
        sys.path.insert(0, str(src_dir))


def _encrypted_mount(path):
    _ensure_src_path()
    from goodmorning.security.briefing_accounts import encrypted_mount

    return encrypted_mount(path)


def _validate_no_symlink_components(root, target):
    """Validate every path component from `root` down to `target` (no symlinks anywhere)."""
    root = Path(root).absolute()
    target = Path(target).absolute()
    root_st = root.lstat()
    if stat_mod.S_ISLNK(root_st.st_mode) or not stat_mod.S_ISDIR(root_st.st_mode):
        raise ValueError(f"Unsafe root directory: {root}")
    if root.resolve() != root:
        raise ValueError(f"Root path resolves through a symlink: {root}")
    try:
        rel = target.relative_to(root)
    except ValueError as error:
        raise ValueError(f"Path {target} escapes root {root}") from error
    cur = root
    for part in rel.parts:
        if part in ("", ".", ".."):
            raise ValueError(f"Unsafe path component in {target}")
        cur = cur / part
        st = cur.lstat()
        if stat_mod.S_ISLNK(st.st_mode):
            raise ValueError(f"Refusing symlinked path component: {cur}")
    if target.resolve() != target:
        raise ValueError(f"Path resolves through a symlink: {target}")
    return target


def _safe_existing_subpath(root, *parts):
    """Return validated non-symlink target under `root`, or None if missing; raises on symlinks."""
    root = Path(root).absolute()
    cur = root
    root_st = cur.lstat()
    if stat_mod.S_ISLNK(root_st.st_mode) or not stat_mod.S_ISDIR(root_st.st_mode):
        raise ValueError(f"Unsafe root directory: {root}")
    if cur.resolve() != cur:
        raise ValueError(f"Root path resolves through a symlink: {root}")
    for raw in parts:
        for part in Path(raw).parts:
            if part in ("", ".", "..", "/"):
                raise ValueError(f"Unsafe path component: {raw!r}")
            cur = cur / part
            try:
                st = cur.lstat()
            except FileNotFoundError:
                return None
            if stat_mod.S_ISLNK(st.st_mode):
                raise ValueError(f"Refusing symlinked path component: {cur}")
    if cur.resolve() != cur:
        raise ValueError(f"Path resolves through a symlink: {cur}")
    return cur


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
    runtime = Path(runtime).absolute()
    root = _safe_existing_subpath(runtime, "browser-images")
    if root is None or not root.is_dir():
        return report
    today_date = (
        Date.today()
        if today is None
        else (Date.fromisoformat(today) if isinstance(today, str) else today)
    )
    remaining_date_dirs = []
    for entry in sorted(root.iterdir()):
        st = entry.lstat()
        if stat_mod.S_ISLNK(st.st_mode) or not stat_mod.S_ISDIR(st.st_mode):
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

    objects_dir = _safe_existing_subpath(runtime, "browser-images", "objects")
    if objects_dir is None or not objects_dir.is_dir():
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
        st = obj.lstat()
        if stat_mod.S_ISLNK(st.st_mode) or not stat_mod.S_ISREG(st.st_mode):
            continue
        if not _OBJECT_FILE_RE.fullmatch(obj.name):
            continue
        if obj.name not in referenced:
            obj.unlink()
            report["objects_removed"] += 1

    catalog = _safe_existing_subpath(
        runtime, "browser-images", "objects", "catalog.sqlite"
    )
    if catalog is not None and catalog.is_file():
        con = sqlite3.connect(str(catalog), timeout=15)
        try:
            con.execute("PRAGMA temp_store=MEMORY")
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
        except sqlite3.Error as error:
            log(f"catalog prune failed ({catalog}): {error}")
        finally:
            con.close()
    return report


def gc_jobs_and_transients(
    runtime,
    *,
    older_than_days=JOB_RETENTION_DAYS,
    today=None,
    now=None,
    allow_registry_rewrite=True,
):
    """Prune old terminal jobs via session_inventory patterns and remove orphaned old transients.

    When `allow_registry_rewrite` is False (e.g. account viewer is running with `jobs` in RAM),
    `jobs.json` is never rewritten so the live viewer cannot overwrite pruned entries later.
    """
    report = {
        "pruned_jobs": 0,
        "transients_removed": 0,
        "orphans_removed": 0,
        "registry_skipped": not allow_registry_rewrite,
    }
    runtime = Path(runtime).absolute()
    job_dir = _safe_existing_subpath(runtime, "browser-jobs")
    if job_dir is None or not job_dir.is_dir():
        return report
    today_iso = (
        Date.today().isoformat()
        if today is None
        else (today.isoformat() if isinstance(today, Date) else str(today))
    )
    now_ts = time.time() if now is None else now

    _ensure_src_path()
    from goodmorning.web import session_inventory

    registry = _safe_existing_subpath(runtime, "browser-jobs", "jobs.json")
    if allow_registry_rewrite and registry is not None and registry.is_file():
        pruned = session_inventory.prune_jobs(
            runtime, older_than_days=older_than_days, today=today_iso, apply=True
        )
        report["pruned_jobs"] = len(pruned["pruned"])
        report["transients_removed"] = pruned["transients_removed"]

    # Sweep orphaned transient files whose job ID is absent from jobs.json and older than window.
    active_ids = set()
    if registry is not None and registry.is_file():
        try:
            jobs = json.loads(registry.read_text(encoding="utf-8"))
            if not isinstance(jobs, dict):
                return report
            active_ids = {
                job.get("id")
                for job in jobs.values()
                if isinstance(job, dict) and isinstance(job.get("id"), str)
            }
        except (OSError, ValueError):
            return report
    cutoff = now_ts - older_than_days * 86400
    for entry in sorted(job_dir.iterdir()):
        st = entry.lstat()
        if stat_mod.S_ISLNK(st.st_mode) or not stat_mod.S_ISREG(st.st_mode):
            continue
        match = _JOB_TRANSIENT_RE.fullmatch(entry.name)
        if not match or match.group(1) in active_ids:
            continue
        try:
            if st.st_mtime < cutoff:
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


def _vacuum_sqlite(path, *, mount_root, tmp_dir=None, require_encrypted=False):
    """Run SQLite VACUUM safely on a validated non-symlink DB without spilling plaintext to /tmp."""
    mount_root = Path(mount_root).absolute()
    if require_encrypted:
        _encrypted_mount(mount_root)
    target = _validate_no_symlink_components(mount_root, Path(path).absolute())
    st = target.lstat()
    if stat_mod.S_ISLNK(st.st_mode) or not stat_mod.S_ISREG(st.st_mode):
        raise ValueError(f"Refusing non-regular database path: {target}")
    use_memory_temp = True
    if tmp_dir is not None:
        safe_tmp = _validate_no_symlink_components(mount_root, Path(tmp_dir).absolute())
        if safe_tmp.is_dir() and os.environ.get("SQLITE_TMPDIR") == str(safe_tmp):
            use_memory_temp = False
    con = sqlite3.connect(str(target), timeout=30, isolation_level=None)
    try:
        con.execute("PRAGMA busy_timeout=30000")
        if use_memory_temp:
            # Never spill unencrypted VACUUM temp files onto /tmp or root disk.
            con.execute("PRAGMA temp_store=MEMORY")
        con.execute("VACUUM")
        return True
    finally:
        con.close()


def _vacuum_state_path():
    return STATE / "last-vacuum.json"


def _should_vacuum(now_ts, *, interval_seconds=VACUUM_INTERVAL_SECONDS, force=False):
    if force:
        return True
    state_file = _vacuum_state_path()
    if not state_file.exists() or state_file.is_symlink():
        return True
    try:
        last = json.loads(state_file.read_text(encoding="utf-8")).get("last_vacuum")
        return not isinstance(last, (int, float)) or (now_ts - last) >= interval_seconds
    except (OSError, ValueError):
        return True


def _unit_confirmed_inactive(unit):
    """True only when systemctl explicitly reports the unit as inactive or failed (exit 3)."""
    try:
        result = subprocess.run(
            ["systemctl", "is-active", unit],
            capture_output=True,
            text=True,
            errors="replace",
            timeout=10,
            check=False,
        )
    except (OSError, subprocess.SubprocessError, UnicodeError):
        return False
    return result.returncode == 3 and result.stdout.strip() in {"inactive", "failed"}


def _is_viewer_active(identifier):
    return not _unit_confirmed_inactive(f"goodmorning-viewer@{identifier}.service")


def _run_account_gc_in_process(
    volume,
    *,
    today=None,
    now=None,
    do_vacuum=False,
    allow_registry_rewrite=False,
    require_encrypted=False,
):
    """Execute per-account GC (images, jobs, SQLite VACUUM) under the account's own UID/GID."""
    volume = Path(volume).absolute()
    if require_encrypted:
        _encrypted_mount(volume)
    runtime = _safe_existing_subpath(volume, "secretary")
    if runtime is None or not runtime.is_dir():
        return {"images": None, "jobs": None, "vacuumed": [], "errors": []}

    enc_tmp = _safe_existing_subpath(volume, "tmp")
    if enc_tmp is not None and not enc_tmp.is_dir():
        enc_tmp = None

    result = {"images": None, "jobs": None, "vacuumed": [], "errors": []}
    try:
        result["images"] = gc_browser_images(runtime, today=today)
    except Exception as error:
        log(f"account gc images failed ({runtime}): {error}")
        result["errors"].append(f"images: {error}")

    try:
        result["jobs"] = gc_jobs_and_transients(
            runtime,
            today=today,
            now=now,
            allow_registry_rewrite=allow_registry_rewrite,
        )
    except Exception as error:
        log(f"account gc jobs failed ({runtime}): {error}")
        result["errors"].append(f"jobs: {error}")

    if do_vacuum:
        for rel in (
            ("secretary", "calendar.sqlite"),
            ("secretary", "inbox.sqlite"),
            ("secretary", "browser-images", "objects", "catalog.sqlite"),
        ):
            try:
                candidate = _safe_existing_subpath(volume, *rel)
                if candidate is not None and candidate.is_file():
                    if _vacuum_sqlite(
                        candidate,
                        mount_root=volume,
                        tmp_dir=enc_tmp,
                        require_encrypted=require_encrypted,
                    ):
                        result["vacuumed"].append(str(candidate))
            except Exception as error:
                log(f"account vacuum failed ({volume / Path(*rel)}): {error}")
                result["errors"].append(f"vacuum {'/'.join(rel)}: {error}")
    return result


def _run_account_gc_dropped(
    volume,
    *,
    today=None,
    now=None,
    do_vacuum=False,
    allow_registry_rewrite=False,
    require_encrypted=True,
):
    """Run per-account GC dropped to the account directory's non-root UID/GID via subprocess."""
    volume = Path(volume).absolute()
    if require_encrypted:
        _encrypted_mount(volume)
    runtime = _safe_existing_subpath(volume, "secretary")
    if runtime is None or not runtime.is_dir():
        return {"images": None, "jobs": None, "vacuumed": [], "errors": []}
    st = runtime.lstat()
    uid, gid = st.st_uid, st.st_gid
    if uid == 0 or gid == 0:
        raise ValueError(
            f"Refusing per-account GC on root-owned runtime directory: {runtime}"
        )
    enc_tmp = _safe_existing_subpath(volume, "tmp")
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "PYTHONDONTWRITEBYTECODE": "1",
    }
    if enc_tmp is not None and enc_tmp.is_dir():
        env["TMPDIR"] = str(enc_tmp)
        env["SQLITE_TMPDIR"] = str(enc_tmp)
    payload = json.dumps(
        {
            "volume": str(volume),
            "today": today.isoformat() if isinstance(today, Date) else today,
            "now": now,
            "do_vacuum": bool(do_vacuum),
            "allow_registry_rewrite": bool(allow_registry_rewrite),
            "require_encrypted": bool(require_encrypted),
        }
    )
    proc = subprocess.run(
        [native.PYTHON, "-B", str(Path(__file__).resolve()), "_account-gc", payload],
        user=uid,
        group=gid,
        extra_groups=[],
        umask=0o077,
        env=env,
        capture_output=True,
        text=True,
        timeout=300,
        check=True,
    )
    return json.loads(proc.stdout.strip().splitlines()[-1])


def run_gc(
    identifiers,
    store,
    *,
    base=None,
    today=None,
    now=None,
    force_vacuum=False,
    require_encrypted=None,
    viewer_active_fn=None,
):
    """Run safe maintenance GC across accounts.sqlite and each provisioned account runtime."""
    base_dir = native.BASE if base is None else Path(base)
    now_ts = time.time() if now is None else now
    is_root = os.geteuid() == 0
    if require_encrypted is None:
        require_encrypted = not getattr(store, "testing", False)
    check_viewer = _is_viewer_active if viewer_active_fn is None else viewer_active_fn
    do_vacuum = _should_vacuum(now_ts, force=force_vacuum)
    summary = {"auth": None, "accounts": {}, "vacuumed": [], "errors": []}

    if hasattr(store, "db"):
        try:
            summary["auth"] = gc_auth_db(store, now=now_ts)
        except Exception as error:
            log(f"auth db cleanup failed: {error}")
            summary["errors"].append(f"auth: {error}")

    if do_vacuum and hasattr(store, "path") and hasattr(store, "directory"):
        try:
            if hasattr(store, "check"):
                store.check()
            if _vacuum_sqlite(
                store.path,
                mount_root=store.directory,
                tmp_dir=None,
                require_encrypted=require_encrypted,
            ):
                summary["vacuumed"].append(str(store.path))
        except Exception as error:
            log(f"auth db vacuum failed: {error}")
            summary["errors"].append(f"auth_vacuum: {error}")

    for identifier in identifiers:
        if not isinstance(identifier, str) or not _ACCOUNT_ID_RE.fullmatch(identifier):
            log(f"skipping invalid account identifier: {identifier!r}")
            summary["errors"].append(f"account {identifier!r}: invalid identifier")
            continue
        volume = base_dir / identifier
        try:
            if not volume.exists():
                continue
            allow_rewrite = not check_viewer(identifier)
            if is_root:
                acct_report = _run_account_gc_dropped(
                    volume,
                    today=today,
                    now=now_ts,
                    do_vacuum=do_vacuum,
                    allow_registry_rewrite=allow_rewrite,
                    require_encrypted=require_encrypted,
                )
            else:
                acct_report = _run_account_gc_in_process(
                    volume,
                    today=today,
                    now=now_ts,
                    do_vacuum=do_vacuum,
                    allow_registry_rewrite=allow_rewrite,
                    require_encrypted=require_encrypted,
                )
            summary["accounts"][identifier] = {
                "images": acct_report.get("images"),
                "jobs": acct_report.get("jobs"),
            }
            summary["vacuumed"].extend(acct_report.get("vacuumed") or [])
            for err in acct_report.get("errors") or []:
                summary["errors"].append(f"{identifier}: {err}")
        except Exception as error:
            log(f"account gc failed ({identifier}): {error}")
            summary["errors"].append(f"{identifier}: {error}")

    if do_vacuum and summary["vacuumed"] and (STATE.exists() or HOLD.exists()):
        try:
            _atomic_write_json(
                _vacuum_state_path(), {"last_vacuum": now_ts}, mode=0o600
            )
        except Exception as error:
            log(f"vacuum timestamp update failed: {error}")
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
        try:
            HOLD.unlink(missing_ok=True)
        except OSError:
            pass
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
    sys.dont_write_bytecode = True
    # Internal dropped-privilege worker invoked by root `run_gc` under an account's non-root UID/GID.
    if len(argv) == 2 and argv[0] == "_account-gc":
        assert os.geteuid() != 0, "Account GC worker must never run as root"
        params = json.loads(argv[1])
        result = _run_account_gc_in_process(
            params["volume"],
            today=params.get("today"),
            now=params.get("now"),
            do_vacuum=bool(params.get("do_vacuum")),
            allow_registry_rewrite=bool(params.get("allow_registry_rewrite")),
            require_encrypted=bool(params.get("require_encrypted", True)),
        )
        print(json.dumps(result, separators=(",", ":")))
        return 0
    assert os.geteuid() == 0, "Run as root"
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
