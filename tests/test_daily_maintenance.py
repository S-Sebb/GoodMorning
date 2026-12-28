"""The server's maintenance hooks never interrupt work and always resume the website."""

import importlib.util
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from support import TEMP_ROOT

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("maintain", ROOT / "deploy/maintain.py")
maintain = importlib.util.module_from_spec(spec)
spec.loader.exec_module(maintain)


class Pause:
    def __init__(self, by=None):
        self.state = {"enabled": True, "by": by} if by else None

    def get_state(self, store):
        return self.state

    def set_state(self, store, enabled, *, reason=None, by=None):
        self.state = {"enabled": True, "by": by} if enabled else None


class MaintenanceTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.pause, self.gateway = Pause(), mock.Mock()
        self.versions = ["3.14.8", "3.14.8"]
        for name, value in {
            "STATE": root / "state",
            "HOLD": root / "state/hold.json",
            "clients": lambda: (["a" * 32], "store", self.gateway, {}, self.pause),
            "python_version": lambda: self.versions.pop(0),
            "subprocess": mock.Mock(),
            "wait_ready": mock.Mock(return_value=None),
            "urlopen": mock.MagicMock(return_value=mock.MagicMock(status=200)),
        }.items():
            patcher = mock.patch.object(maintain, name, value)
            patcher.start()
            self.addCleanup(patcher.stop)
        for name, value in {
            "wait_idle": lambda idle, timeout: None,
            "reserve": mock.Mock(),
        }.items():
            patcher = mock.patch.object(maintain.native, name, value)
            patcher.start()
            self.addCleanup(patcher.stop)

    def test_hold_python_and_finish_resume_the_website(self):
        self.assertEqual(maintain.hold(), 0)
        self.assertEqual(self.pause.state["by"], maintain.BY)
        self.assertTrue(maintain.HOLD.exists())
        self.assertEqual(maintain.python(), 0)
        self.assertEqual(maintain.finish(), 0)
        self.assertIsNone(self.pause.state)
        self.gateway.clear_ticket.assert_called_once()
        self.assertFalse(maintain.HOLD.exists())
        self.assertEqual(maintain.finish(), 0, "finish is safe to repeat")
        self.gateway.clear_ticket.assert_called_once()

    def test_changed_python_asks_for_a_reboot_and_needs_a_hold(self):
        with self.assertRaises(SystemExit):
            maintain.python()
        maintain.subprocess.run.assert_not_called()
        maintain.hold()
        self.versions = ["3.14.8", "3.14.9"]
        self.assertEqual(maintain.python(), maintain.PYTHON_CHANGED)
        self.assertTrue(
            maintain.HOLD.exists(), "The boot unit finishes after the reboot"
        )

    def test_busy_accounts_resume_at_once_without_a_hold(self):
        maintain.native.wait_idle = lambda idle, timeout: "A session is busy"
        self.assertEqual(maintain.hold(), maintain.NOT_HELD)
        self.assertIsNone(self.pause.state)
        self.assertFalse(maintain.HOLD.exists())

    def test_someone_elses_pause_and_an_earlier_hold_are_left_alone(self):
        self.pause = Pause(by="GoodMorning agent")
        self.assertEqual(maintain.hold(), maintain.NOT_HELD)
        self.assertEqual(self.pause.state["by"], "GoodMorning agent")
        maintain.resume("store", self.pause)
        self.assertEqual(self.pause.state["by"], "GoodMorning agent")
        self.pause = Pause()
        maintain.hold()
        self.assertEqual(maintain.hold(), maintain.NOT_HELD)
        self.assertEqual(self.pause.state["by"], maintain.BY)

    def test_a_crash_while_holding_still_resumes(self):
        maintain.native.reserve = mock.Mock(side_effect=KeyboardInterrupt)
        with self.assertRaises(KeyboardInterrupt):
            maintain.hold()
        self.assertIsNone(self.pause.state)
        self.gateway.clear_ticket.assert_called_once()
        self.assertFalse(maintain.HOLD.exists())


class MaintenanceUnitTests(unittest.TestCase):
    def test_deployments_install_only_the_boot_unit(self):
        helper = maintain.native
        self.assertEqual(
            helper.MAINTENANCE_UNITS, ("goodmorning-maintenance-boot.service",)
        )
        for unit in helper.OBSOLETE_UNITS:
            self.assertNotIn(unit, helper.UNITS)
            self.assertFalse((ROOT / "deploy" / unit).exists())
        boot = (ROOT / "deploy/goodmorning-maintenance-boot.service").read_text()
        self.assertIn("/opt/goodmorning/current/deploy/maintain.py finish", boot)
        self.assertIn(
            "ConditionPathExists=/var/lib/goodmorning-maintenance/hold.json", boot
        )

    def test_new_units_install_without_a_rollback_copy(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as name:
            root = Path(name)
            (root / "backup").mkdir()
            (root / "source.timer").write_text("new")
            target = root / "target.timer"
            self.assertTrue(
                maintain.native.install(root / "source.timer", target, root / "backup")
            )
            self.assertEqual(target.read_text(), "new")
            self.assertFalse((root / "backup" / "target.timer").exists())
            self.assertFalse(
                maintain.native.install(root / "source.timer", target, root / "backup")
            )

    def test_write_hold_is_atomic_and_gc_cleans_images_jobs_and_sqlite(self):
        import hashlib
        import json
        import os
        import sqlite3
        import time

        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as name:
            root = Path(name)
            state_dir = root / "state"
            hold_path = state_dir / "hold.json"
            vacuum_path = state_dir / "last-vacuum.json"
            with (
                mock.patch.object(maintain, "STATE", state_dir),
                mock.patch.object(maintain, "HOLD", hold_path),
            ):
                maintain.write_hold(
                    {"ticket": {"maintenance": "2026-12-28"}, "paused": 100.0}
                )
                self.assertEqual(hold_path.stat().st_mode & 0o777, 0o600)
                self.assertEqual([p.name for p in state_dir.iterdir()], ["hold.json"])

                # Account runtime fixture for browser-images + browser-jobs GC.
                acct = "a" * 32
                runtime = root / "live" / acct / "secretary"
                images = runtime / "browser-images"
                objects = images / "objects"
                objects.mkdir(parents=True)
                keep_sha = hashlib.sha256(b"keep").hexdigest()
                dead_sha = hashlib.sha256(b"dead").hexdigest()
                (objects / f"{keep_sha}.webp").write_bytes(b"keep")
                (objects / f"{dead_sha}.webp").write_bytes(b"dead")
                cat = sqlite3.connect(objects / "catalog.sqlite")
                cat.execute(
                    "CREATE TABLE previews (url TEXT PRIMARY KEY, entry TEXT NOT NULL)"
                )
                cat.execute(
                    "INSERT INTO previews VALUES (?,?)",
                    ("https://a.test", json.dumps({"file": f"{keep_sha}.webp"})),
                )
                cat.execute(
                    "INSERT INTO previews VALUES (?,?)",
                    ("https://b.test", json.dumps({"file": f"{dead_sha}.webp"})),
                )
                cat.commit()
                cat.close()

                old_day = images / "2026-10-01"
                old_day.mkdir()
                (old_day / "manifest.json").write_text(
                    json.dumps(
                        {
                            "https://b.test": {
                                "status": "cached",
                                "sha256": dead_sha,
                                "file": f"{dead_sha}.webp",
                            }
                        }
                    )
                )
                recent_day = images / "2026-12-25"
                recent_day.mkdir()
                (recent_day / "manifest.json").write_text(
                    json.dumps(
                        {
                            "https://a.test": {
                                "status": "cached",
                                "sha256": keep_sha,
                                "file": f"{keep_sha}.webp",
                            }
                        }
                    )
                )

                # Jobs + orphaned transient fixture.
                jobs_dir = runtime / "browser-jobs"
                jobs_dir.mkdir(parents=True)
                old_job_id = "1" * 32
                live_job_id = "2" * 32
                orphan_id = "3" * 32
                (jobs_dir / "jobs.json").write_text(
                    json.dumps(
                        {
                            "2026-10-01.gm": {
                                "id": old_job_id,
                                "date": "2026-10-01",
                                "kind": "gm",
                                "state": "complete",
                            },
                            "2026-12-28.gm": {
                                "id": live_job_id,
                                "date": "2026-12-28",
                                "kind": "gm",
                                "state": "running",
                            },
                        }
                    )
                )
                (jobs_dir / f"{old_job_id}.context.json").write_text("{}")
                orphan = jobs_dir / f"{orphan_id}.preview.json"
                orphan.write_text("{}")
                now_ts = time.time()
                os.utime(orphan, (now_ts - 20 * 86400, now_ts - 20 * 86400))

                # Auth SQLite fixture with expired/idle sessions and stale attempts.
                from goodmorning.security.briefing_accounts import Accounts

                (root / "accounts").mkdir()
                store = Accounts(root / "accounts", testing=True, n=16384)
                with store.db() as db:
                    db.execute(
                        "INSERT INTO sessions VALUES (?,?,?,?,?,?,?,?,?)",
                        ("expired", None, None, "c", "h", 1, 1, now_ts - 10, 0),
                    )
                    db.execute(
                        "INSERT INTO sessions VALUES (?,?,?,?,?,?,?,?,?)",
                        (
                            "idle",
                            None,
                            None,
                            "c",
                            "h",
                            1,
                            now_ts - 3600,
                            now_ts + 3600,
                            0,
                        ),
                    )
                    db.execute(
                        "INSERT INTO sessions VALUES (?,?,?,?,?,?,?,?,?)",
                        (
                            "active",
                            None,
                            None,
                            "c",
                            "h",
                            now_ts,
                            now_ts,
                            now_ts + 3600,
                            0,
                        ),
                    )
                    db.execute(
                        "INSERT INTO attempts VALUES (?,?,?)", ("old", now_ts - 1200, 3)
                    )
                    db.execute(
                        "INSERT INTO attempts VALUES (?,?,?)", ("fresh", now_ts - 60, 1)
                    )

                with mock.patch.object(maintain.os, "geteuid", return_value=1000):
                    summary = maintain.run_gc(
                        [acct],
                        store,
                        base=root / "live",
                        today="2026-12-28",
                        now=now_ts,
                        force_vacuum=True,
                        require_encrypted=False,
                        viewer_active_fn=lambda _: False,
                    )
                self.assertFalse(old_day.exists())
                self.assertTrue(recent_day.exists())
                self.assertTrue((objects / f"{keep_sha}.webp").exists())
                self.assertFalse((objects / f"{dead_sha}.webp").exists())
                self.assertTrue((objects / "catalog.sqlite").exists())
                self.assertEqual(summary["accounts"][acct]["images"]["dirs_removed"], 1)
                self.assertEqual(
                    summary["accounts"][acct]["images"]["objects_removed"], 1
                )
                self.assertEqual(
                    summary["accounts"][acct]["images"]["catalog_pruned"], 1
                )
                self.assertEqual(summary["accounts"][acct]["jobs"]["pruned_jobs"], 1)
                self.assertEqual(
                    summary["accounts"][acct]["jobs"]["orphans_removed"], 1
                )
                self.assertFalse((jobs_dir / f"{old_job_id}.context.json").exists())
                self.assertFalse(orphan.exists())
                self.assertEqual(
                    summary["auth"], {"sessions_removed": 2, "attempts_removed": 1}
                )
                self.assertIn(str(store.path), summary["vacuumed"])
                self.assertTrue(vacuum_path.exists())

                # Corrupt manifest must skip sweeping objects to avoid deleting referenced files.
                (recent_day / "manifest.json").write_text("{corrupt")
                (objects / f"{dead_sha}.webp").write_bytes(b"dead")
                corrupt_rep = maintain.gc_browser_images(runtime, today="2026-12-28")
                self.assertTrue(corrupt_rep["skipped_sweep"])
                self.assertTrue((objects / f"{dead_sha}.webp").exists())

    def test_gc_error_isolation_live_viewer_skip_symlink_parent_and_sigterm_cleanup(
        self,
    ):
        import json
        import sqlite3
        import time

        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as name:
            root = Path(name)
            state_dir = root / "state"
            hold_path = state_dir / "hold.json"
            vacuum_path = state_dir / "last-vacuum.json"

            acct_bad = "a" * 32
            acct_good = "b" * 32
            # Account A has corrupt jobs.json AND a locked SQLite DB.
            bad_rt = root / "live" / acct_bad / "secretary"
            (bad_rt / "browser-jobs").mkdir(parents=True)
            (bad_rt / "browser-jobs" / "jobs.json").write_text("{not-json")
            bad_db = bad_rt / "calendar.sqlite"
            con = sqlite3.connect(bad_db)
            con.execute("CREATE TABLE t (x INT)")
            con.commit()
            con.close()

            # Account B has a valid expired browser-images dir and valid jobs.json.
            good_rt = root / "live" / acct_good / "secretary"
            (good_rt / "browser-images" / "2026-01-01").mkdir(parents=True)
            (good_rt / "browser-jobs").mkdir(parents=True)
            good_jobs = good_rt / "browser-jobs" / "jobs.json"
            good_jobs.write_text(
                json.dumps(
                    {
                        "2026-01-01.gm": {
                            "id": "1" * 32,
                            "date": "2026-01-01",
                            "kind": "gm",
                            "state": "complete",
                        }
                    }
                )
            )
            good_jobs_before = good_jobs.read_text()

            with (
                mock.patch.object(maintain, "STATE", state_dir),
                mock.patch.object(maintain, "HOLD", hold_path),
            ):
                # 1. With viewer active, jobs.json is NOT rewritten, while images are still pruned;
                #    Account A's corrupt jobs.json / vacuum error does NOT block Account B.
                orig_vacuum = maintain._vacuum_sqlite

                def fail_bad_db(path, **kwargs):
                    if Path(path) == bad_db:
                        raise sqlite3.OperationalError("database is locked")
                    return orig_vacuum(path, **kwargs)

                with (
                    mock.patch.object(maintain.os, "geteuid", return_value=1000),
                    mock.patch.object(
                        maintain, "_vacuum_sqlite", side_effect=fail_bad_db
                    ),
                ):
                    summary = maintain.run_gc(
                        [acct_bad, acct_good],
                        "no-db-store",
                        base=root / "live",
                        today="2026-12-28",
                        now=time.time(),
                        force_vacuum=True,
                        require_encrypted=False,
                        viewer_active_fn=lambda _: True,
                    )
                self.assertFalse((good_rt / "browser-images" / "2026-01-01").exists())
                self.assertEqual(good_jobs.read_text(), good_jobs_before)
                self.assertTrue(
                    summary["accounts"][acct_good]["jobs"]["registry_skipped"]
                )
                self.assertTrue(
                    any("database is locked" in e for e in summary["errors"])
                )

                # 2. Symlinked intermediate parent directory MUST be rejected before SQLite VACUUM.
                outside = root / "outside"
                outside.mkdir()
                outside_db = outside / "real.sqlite"
                sqlite3.connect(outside_db).close()
                vol = root / "live" / ("c" * 32)
                (vol / "secretary").mkdir(parents=True)
                (vol / "secretary" / "linked-dir").symlink_to(
                    outside, target_is_directory=True
                )
                with self.assertRaisesRegex(ValueError, "symlink"):
                    maintain._vacuum_sqlite(
                        vol / "secretary" / "linked-dir" / "real.sqlite",
                        mount_root=vol,
                        require_encrypted=False,
                    )

                # 3. Root-mode GC drops privileges to account UID/GID and refuses root-owned dirs.
                with (
                    mock.patch.object(maintain.os, "geteuid", return_value=0),
                    mock.patch.object(
                        maintain, "_run_account_gc_dropped", return_value={}
                    ) as dropped_mock,
                ):
                    maintain.run_gc(
                        [acct_good],
                        "no-db-store",
                        base=root / "live",
                        today="2026-12-28",
                        now=time.time(),
                        require_encrypted=False,
                        viewer_active_fn=lambda _: True,
                    )
                dropped_mock.assert_called_once()
                fake_root_stat = mock.Mock(st_uid=0, st_gid=0)
                with (
                    mock.patch.object(Path, "lstat", return_value=fake_root_stat),
                    mock.patch.object(
                        maintain, "_safe_existing_subpath", return_value=good_rt
                    ),
                    self.assertRaisesRegex(ValueError, "root-owned"),
                ):
                    maintain._run_account_gc_dropped(
                        root / "live" / acct_good, require_encrypted=False
                    )

                # 4. SIGTERM (SystemExit) during GC inside hold() removes hold.json, clears ticket, resumes.
                pause = Pause()
                gateway = mock.Mock()
                with (
                    mock.patch.object(
                        maintain,
                        "clients",
                        lambda: ([acct_good], "store", gateway, {}, pause),
                    ),
                    mock.patch.object(
                        maintain.native, "wait_idle", lambda idle, timeout: None
                    ),
                    mock.patch.object(maintain.native, "reserve", mock.Mock()),
                    mock.patch.object(
                        maintain,
                        "run_gc",
                        side_effect=SystemExit("Stopped by SIGTERM"),
                    ),
                    self.assertRaises(SystemExit),
                ):
                    maintain.hold()
                self.assertFalse(
                    hold_path.exists(), "hold.json must be cleaned up on SIGTERM"
                )
                self.assertIsNone(pause.state, "Website must resume on SIGTERM")
                gateway.clear_ticket.assert_called_once()

                # 5. systemctl error / empty stdout / unexpected state must fail safe (treat viewer active, skip jobs.json rewrite).
                from types import SimpleNamespace

                for bad_proc in (
                    SimpleNamespace(
                        returncode=1, stdout="", stderr="Failed to connect to bus\n"
                    ),
                    SimpleNamespace(returncode=3, stdout="", stderr=""),
                    SimpleNamespace(returncode=4, stdout="unknown\n", stderr=""),
                    SimpleNamespace(returncode=0, stdout="active\n", stderr=""),
                ):
                    with mock.patch.object(
                        maintain.subprocess, "run", return_value=bad_proc
                    ):
                        self.assertTrue(maintain._is_viewer_active(acct_good), bad_proc)
                with mock.patch.object(
                    maintain.subprocess,
                    "run",
                    side_effect=UnicodeDecodeError("utf-8", b"\xff", 0, 1, "invalid"),
                ):
                    self.assertTrue(maintain._is_viewer_active(acct_good))
                for inactive_state in ("inactive\n", "failed\n"):
                    with mock.patch.object(
                        maintain.subprocess,
                        "run",
                        return_value=SimpleNamespace(
                            returncode=3, stdout=inactive_state, stderr=""
                        ),
                    ):
                        self.assertFalse(
                            maintain._is_viewer_active(acct_good), inactive_state
                        )

                with (
                    mock.patch.object(maintain.os, "geteuid", return_value=1000),
                    mock.patch.object(
                        maintain.subprocess,
                        "run",
                        return_value=SimpleNamespace(
                            returncode=1, stdout="", stderr="bus error"
                        ),
                    ),
                ):
                    err_summary = maintain.run_gc(
                        [acct_good],
                        "no-db-store",
                        base=root / "live",
                        today="2026-12-28",
                        now=time.time(),
                        require_encrypted=False,
                    )
                self.assertTrue(
                    err_summary["accounts"][acct_good]["jobs"]["registry_skipped"]
                )
                self.assertEqual(good_jobs.read_text(), good_jobs_before)


if __name__ == "__main__":
    unittest.main()
