"""Live migration #477: collapse custom.sqlite into inbox.sqlite with backups, parity checks, and restore."""

import io
import json
import sqlite3
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from datetime import UTC, datetime
from pathlib import Path

from support import TEMP_ROOT

REPO = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO / "deploy"))
sys.path.insert(0, str(REPO / "src"))

import migrate_custom_schedules as migration

from goodmorning.records import celebrations, letters, routing
from goodmorning.records.custom_store import CustomStore
from goodmorning.records.inbox_store import InboxStore, initialize
from goodmorning.records.task_store import TaskStore, is_flexible, is_habit
from goodmorning.web.briefing_server import BrowserApp
from goodmorning.web.schedule import compact, tick

ZONE = "Europe/London"
DAY = "2026-10-19"  # Monday
NOW = "2026-10-19T10:00:00+01:00"


def stamp(day, hour=20):
    return f"{day}T{hour:02d}:00:00+01:00"


class CustomScheduleMigrationTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(temp.cleanup)
        self.vault = Path(temp.name) / "vault"
        self.root = self.vault / "secretary"
        self.root.mkdir(parents=True)
        (self.root / "profile.md").write_text(
            f'city: "London, GB"\ntimezone: "{ZONE}"\nnews_country: "GB"\nsecretary_language: "English"\n'
        )
        initialize(self.root)

    def run_main(self, *args, allow_root=True):
        with redirect_stdout(io.StringIO()) as out:
            code = migration.main(
                ["--vault", str(self.vault), *args], allow_root=allow_root
            )
        return code, json.loads(out.getvalue())

    def seed_legacy_account(self):
        """Seed custom.sqlite (flexible + fixed rules, multi-week completions, detail) + inbox.sqlite legacy refs."""
        custom = CustomStore(self.root, write=True)
        try:
            gym = custom.add(
                {
                    "title": "Go to the gym",
                    "detail": "Strength session",
                    "timezone": ZONE,
                    "time_of_day": "evening",
                    "policy": {
                        "base": "interval_days",
                        "interval_days": 2,
                        "start": "2026-10-05",
                        "anchor": "last_completion",
                        "miss_policy": "chase",
                        "weekly_cap": 3,
                        "nightly": "always",
                    },
                },
                "ses_legacy",
                "add-gym",
                stamp("2026-10-05", 9),
            )["id"]
            # Multi-week streak: weeks of 2026-10-05, 2026-10-12, 2026-10-19
            gym_days = [
                ("2026-10-06", "Upper body"),
                ("2026-10-13", "Legs"),
                ("2026-10-15", ""),
                ("2026-10-19", "Full body"),
            ]
            rev = 1
            for day, detail in gym_days:
                rev = custom.report(
                    gym,
                    rev,
                    {"status": "done", "confirmed_completion": True, "detail": detail},
                    "ses_legacy",
                    "gym-" + day,
                    stamp(day),
                    day,
                )["revision"]

            supplements = custom.add(
                {
                    "title": "Take supplements",
                    "timezone": ZONE,
                    "policy": {
                        "base": "weekdays",
                        "weekdays": [0, 1, 2, 3, 4, 5, 6],
                        "start": "2026-10-12",
                        "anchor": "fixed",
                        "miss_policy": "fixed",
                        "weekly_cap": None,
                        "nightly": "due_only",
                    },
                },
                "ses_legacy",
                "add-supp",
                stamp("2026-10-12", 8),
            )["id"]
            custom.report(
                supplements,
                1,
                {"status": "done", "confirmed_completion": True},
                "ses_legacy",
                "supp-19",
                stamp("2026-10-19", 9),
                "2026-10-19",
            )
            gym_rev = custom.show(gym)["revision"]
            supp_rev = custom.show(supplements)["revision"]
        finally:
            custom.close()

        # Insert raw legacy rows directly into inbox.sqlite (representing pre-#477 state):
        # 1) A nudge with when.custom_rule_id pointing at gym
        # 2) A task with follow_up="one-outstanding"
        # 3) A normal one-off task
        inbox = InboxStore(self.root, write=True)
        try:
            nudge_id = inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Bring gym clothes",
                    "task": {
                        "title": "Bring gym clothes",
                        "kind": "nudge",
                        "timezone": ZONE,
                        "when": {"planned_task_id": gym},
                    },
                },
                "ses_legacy",
                "add-nudge",
                NOW,
            )["task_id"]
            # Rewrite stored JSON to pre-#477 legacy field name `custom_rule_id`.
            nudge_raw = json.loads(
                inbox.db.execute(
                    "SELECT data FROM tasks WHERE id=?", (nudge_id,)
                ).fetchone()[0]
            )
            nudge_raw["when"] = {"custom_rule_id": gym}
            inbox.db.execute(
                "UPDATE tasks SET data=? WHERE id=?",
                (json.dumps(nudge_raw), nudge_id),
            )

            chase_id = inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Stretch legs",
                    "task": {
                        "title": "Stretch legs",
                        "timezone": ZONE,
                        "repeat": {"interval_days": 2, "start": "2026-10-12"},
                    },
                },
                "ses_legacy",
                "add-chase",
                NOW,
            )["task_id"]
            chase_raw = json.loads(
                inbox.db.execute(
                    "SELECT data FROM tasks WHERE id=?", (chase_id,)
                ).fetchone()[0]
            )
            chase_raw["follow_up"] = "one-outstanding"
            inbox.db.execute(
                "UPDATE tasks SET data=? WHERE id=?",
                (json.dumps(chase_raw), chase_id),
            )

            oneoff_id = inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Pay water bill",
                    "task": {"title": "Pay water bill", "planned_date": DAY},
                },
                "ses_legacy",
                "add-bill",
                NOW,
            )["task_id"]
            inbox.db.commit()
        finally:
            inbox.close()

        return {
            "gym": gym,
            "gym_rev": gym_rev,
            "supplements": supplements,
            "supp_rev": supp_rev,
            "nudge": nudge_id,
            "chase": chase_id,
            "oneoff": oneoff_id,
        }

    def test_dry_run_migrate_parity_android_and_idempotency(self):
        ids = self.seed_legacy_account()

        # Dry run writes nothing and leaks no titles.
        code, dry = self.run_main("migrate", "--dry-run")
        self.assertEqual(code, 0, dry)
        self.assertEqual(dry["status"], "dry_run")
        self.assertEqual(
            dry["counts"],
            {
                "rules": 2,
                "skipped_rules": 0,
                "completions": 5,
                "when_rewrites": 1,
                "follow_up_rewrites": 1,
            },
        )
        self.assertNotIn("gym", json.dumps(dry).lower())
        self.assertNotIn("supplements", json.dumps(dry).lower())
        self.assertFalse((self.vault / "backups").exists())

        # Wrong --expect fingerprint refuses without mutating.
        code_bad, bad = self.run_main("migrate", "--expect", "0" * 16)
        self.assertEqual(code_bad, 1)
        self.assertEqual(bad["error"], "fingerprint_changed")
        self.assertTrue((self.root / "custom.sqlite").exists())

        # Real migration with matching --expect succeeds and verifies parity.
        code, result = self.run_main("migrate", "--expect", dry["fingerprint"])
        self.assertEqual(code, 0, result)
        self.assertEqual(result["status"], "migrated")
        self.assertTrue(result["verified"])
        self.assertEqual(result["counts"], dry["counts"])
        self.assertFalse((self.root / "custom.sqlite").exists())
        backup = Path(result["backup"])
        self.assertTrue(backup.is_dir())
        self.assertTrue((backup / "files" / "custom.sqlite").is_file())
        self.assertTrue((backup / "files" / "inbox.sqlite").is_file())

        # verify-backup --restore-test passes and leaves no scratch dir behind.
        vcode, vres = self.run_main("verify-backup", str(backup), "--restore-test")
        self.assertEqual(
            (vcode, vres["status"], vres["restore_test"]), (0, "verified", "passed")
        )
        self.assertEqual(
            sorted(p.name for p in backup.iterdir()),
            [
                "committed.json",
                "committing.json",
                "done.json",
                "files",
                "manifest.json",
            ],
        )

        # Inspect migrated inbox.sqlite: IDs, revisions, fields, rewrites, audit event.
        inbox = InboxStore(self.root, write=False)
        try:
            store = TaskStore(inbox)
            gym = store.show(ids["gym"])
            self.assertEqual(gym["id"], ids["gym"])
            self.assertTrue(gym["id"].startswith("cu_"))
            self.assertEqual(gym["revision"], ids["gym_rev"])
            self.assertEqual(gym["category"], "habit")
            self.assertTrue(is_habit(gym))
            self.assertTrue(is_flexible(gym["repeat"]))
            self.assertNotIn("base", gym["repeat"])
            self.assertEqual(gym["time_of_day"], "evening")
            self.assertEqual(
                inbox.db.execute(
                    "SELECT status FROM entries WHERE id=?",
                    (gym["source_entry_id"],),
                ).fetchone()[0],
                "confirmed",
            )

            supp = store.show(ids["supplements"])
            self.assertEqual(supp["id"], ids["supplements"])
            self.assertEqual(supp["revision"], ids["supp_rev"])
            self.assertTrue(is_habit(supp))
            self.assertFalse(is_flexible(supp["repeat"]))

            nudge = store.show(ids["nudge"])
            self.assertEqual(nudge["when"], {"planned_task_id": ids["gym"]})

            chase = store.show(ids["chase"])
            self.assertNotIn("follow_up", chase)
            self.assertEqual(chase["repeat"]["miss_policy"], "chase")
            self.assertFalse(chase["habit"])
            self.assertFalse(is_habit(chase))
            self.assertEqual(chase["category"], "routine")

            # Audit row recorded in task_events.
            audit = inbox.db.execute(
                "SELECT action, item_id FROM task_events WHERE action='migrate-custom'"
            ).fetchone()
            self.assertIsNotNone(audit)
            self.assertEqual(audit["item_id"], "migration:custom-477")

            # Linked nudge follows migrated cu_* gym task due days (done on 19th -> waiting on 20th, due on 21st).
            self.assertNotIn(
                "Bring gym clothes",
                {
                    r["title"]
                    for r in routing.prepare(self.root, "2026-10-20", "gm")["tasks"][
                        "items"
                    ]
                },
            )
            self.assertIn(
                "Bring gym clothes",
                {
                    r["title"]
                    for r in routing.prepare(self.root, "2026-10-21", "gm")["tasks"][
                        "items"
                    ]
                },
            )
        finally:
            inbox.close()

        # Weekly Letters streaks & counts match exactly (gym: 1 time this week, 3-week streak; supplements: 1 time, 1-week streak).
        facts = letters.facts(self.root, "2026-10-19", "en")
        self.assertEqual(
            facts["habits"],
            [["Go to the gym", 1, 3], ["Take supplements", 1, 1]],
        )
        self.assertEqual(facts["finished"], [])

        # Celebrations counts migrated habit completions too (4 gym + 1 supplements = 5).
        self.assertEqual(celebrations.tasks_done(self.root, ZONE), 5)

        # Android compact() and tick() work seamlessly on migrated cu_* IDs with monotonic revision.
        app = BrowserApp(self.root, now=lambda: datetime(2026, 10, 21, 9, tzinfo=UTC))
        payload = compact(app)
        today_tasks = {t["id"]: t for t in payload["days"][0]["tasks"] if "id" in t}
        self.assertIn(ids["gym"], today_tasks)
        gym_row = today_tasks[ids["gym"]]
        self.assertEqual(
            (
                gym_row["kind"],
                gym_row["done"],
                gym_row["tickable"],
                gym_row["time_of_day"],
                gym_row["revision"],
            ),
            ("routine", False, True, "evening", ids["gym_rev"]),
        )
        tick_receipt = tick(
            app,
            {
                "id": ids["gym"],
                "date": "2026-10-21",
                "revision": ids["gym_rev"],
                "done": True,
                "key": "android_tick_migrated_1",
            },
        )
        self.assertTrue(tick_receipt["saved"])
        self.assertEqual(tick_receipt["revision"], ids["gym_rev"] + 1)

        # Idempotency: re-running migrate now returns nothing_to_migrate.
        code2, rerun = self.run_main("migrate")
        self.assertEqual((code2, rerun["status"]), (0, "nothing_to_migrate"))

        # Even if an old custom.sqlite reappeared alongside already-migrated tasks, re-running skips existing rules & completions.
        (self.root / "custom.sqlite").write_bytes(
            (backup / "files" / "custom.sqlite").read_bytes()
        )
        code3, replay = self.run_main("migrate")
        self.assertEqual(code3, 0, replay)
        self.assertEqual(replay["status"], "migrated")
        self.assertEqual(
            (
                replay["counts"]["rules"],
                replay["counts"]["skipped_rules"],
                replay["counts"]["completions"],
            ),
            (0, 2, 0),
        )
        self.assertFalse((self.root / "custom.sqlite").exists())

    def test_restore_round_trip_and_refusal_after_post_migration_write(self):
        ids = self.seed_legacy_account()

        code, result = self.run_main("migrate")
        self.assertEqual((code, result["status"]), (0, "migrated"))
        backup = result["backup"]
        self.assertFalse((self.root / "custom.sqlite").exists())

        # Restore puts custom.sqlite and original inbox.sqlite back cleanly.
        rcode, rres = self.run_main("restore", backup)
        self.assertEqual((rcode, rres["status"]), (0, "restored"))
        self.assertTrue((self.root / "custom.sqlite").exists())
        # Verify restored custom.sqlite has the original rules & completions.
        cdb = sqlite3.connect(self.root / "custom.sqlite")
        try:
            self.assertEqual(
                cdb.execute("SELECT COUNT(*) FROM custom_rules").fetchone()[0], 2
            )
            self.assertEqual(
                cdb.execute("SELECT COUNT(*) FROM custom_completions").fetchone()[0], 5
            )
        finally:
            cdb.close()
        # Original inbox.sqlite has no migrated cu_* tasks again.
        inbox = InboxStore(self.root, write=False)
        try:
            self.assertIsNone(
                inbox.db.execute(
                    "SELECT 1 FROM tasks WHERE id=?", (ids["gym"],)
                ).fetchone()
            )
        finally:
            inbox.close()

        # Restoring a second time is idempotent.
        self.assertEqual(
            self.run_main("restore", backup)[1]["status"], "already_restored"
        )

        # Migrate again, then write a new task -> restore MUST refuse to avoid data loss!
        code2, result2 = self.run_main("migrate")
        self.assertEqual((code2, result2["status"]), (0, "migrated"))
        inbox = InboxStore(self.root, write=True)
        try:
            inbox.mutate(
                "add",
                {"kind": "todo", "raw": "Post-migration task"},
                "ses_new",
                "post-1",
                NOW,
            )
        finally:
            inbox.close()
        refused_code, refused = self.run_main("restore", result2["backup"])
        self.assertEqual((refused_code, refused["error"]), (1, "inbox_changed"))
        self.assertFalse((self.root / "custom.sqlite").exists())

    def test_empty_account_and_missing_runtime(self):
        code, res = self.run_main("migrate")
        self.assertEqual((code, res["status"]), (0, "nothing_to_migrate"))
        (self.root / "profile.md").unlink()
        code2, res2 = self.run_main("migrate")
        self.assertEqual((code2, res2["status"]), (0, "no_runtime"))

    def test_verify_parity_failure_rolls_back_transaction(self):
        from unittest.mock import patch

        ids = self.seed_legacy_account()
        with patch.object(
            migration,
            "verify_parity",
            side_effect=ValueError("verification_failed: synthetic parity mismatch"),
        ):
            code, res = self.run_main("migrate")
        self.assertEqual((code, res["error"]), (1, "verification_failed"))
        # Transaction rolled back: no migrated cu_* tasks in inbox.sqlite and custom.sqlite stays intact.
        self.assertTrue((self.root / "custom.sqlite").exists())
        inbox = InboxStore(self.root, write=False)
        try:
            self.assertIsNone(
                inbox.db.execute(
                    "SELECT 1 FROM tasks WHERE id=?", (ids["gym"],)
                ).fetchone()
            )
            self.assertIsNone(
                inbox.db.execute(
                    "SELECT 1 FROM task_events WHERE action='migrate-custom'"
                ).fetchone()
            )
        finally:
            inbox.close()

    def test_crash_after_commit_before_done_remains_restorable(self):
        ids = self.seed_legacy_account()
        code, result = self.run_main("migrate")
        self.assertEqual((code, result["status"]), (0, "migrated"))
        backup = Path(result["backup"])
        # Simulate crash immediately after COMMIT: only committing.json exists (no committed.json or done.json).
        (backup / "committed.json").unlink()
        (backup / "done.json").unlink()
        rcode, rres = self.run_main("restore", str(backup))
        self.assertEqual((rcode, rres["status"]), (0, "restored"))
        self.assertTrue((self.root / "custom.sqlite").exists())
        inbox = InboxStore(self.root, write=False)
        try:
            self.assertIsNone(
                inbox.db.execute(
                    "SELECT 1 FROM tasks WHERE id=?", (ids["gym"],)
                ).fetchone()
            )
        finally:
            inbox.close()

    def test_wal_mode_post_migration_write_refuses_restore(self):
        self.seed_legacy_account()
        # Enable WAL mode on inbox.sqlite before migration.
        conn = sqlite3.connect(self.root / "inbox.sqlite")
        try:
            mode = conn.execute("PRAGMA journal_mode=WAL").fetchone()[0]
            self.assertEqual(mode.lower(), "wal")
            conn.commit()
        finally:
            conn.close()

        code, result = self.run_main("migrate")
        self.assertEqual((code, result["status"]), (0, "migrated"))
        backup = result["backup"]

        # Keep an open reader + disable autocheckpoint so a new committed write stays ONLY in inbox.sqlite-wal.
        inbox_main_before = (self.root / "inbox.sqlite").read_bytes()
        reader = sqlite3.connect(self.root / "inbox.sqlite")
        try:
            reader.execute("BEGIN")
            reader.execute("SELECT COUNT(*) FROM tasks").fetchone()
            writer = sqlite3.connect(self.root / "inbox.sqlite")
            try:
                writer.execute("PRAGMA wal_autocheckpoint=0")
                writer.execute(
                    "UPDATE tasks SET updated_at='2026-10-25T12:00:00+00:00' WHERE rowid=1"
                )
                writer.commit()
            finally:
                writer.close()
            # Main DB bytes didn't change, committed write sits in -wal.
            self.assertTrue((self.root / "inbox.sqlite-wal").exists())
            self.assertGreater((self.root / "inbox.sqlite-wal").stat().st_size, 0)
            self.assertEqual(
                (self.root / "inbox.sqlite").read_bytes(), inbox_main_before
            )
        finally:
            reader.close()

        # restore MUST detect the committed WAL write via consistent snapshot/logical digest and refuse!
        rcode, rres = self.run_main("restore", backup)
        self.assertEqual((rcode, rres["error"]), (1, "inbox_changed"))
        self.assertFalse((self.root / "custom.sqlite").exists())
        # Confirm the newer WAL write was NOT lost.
        check = sqlite3.connect(self.root / "inbox.sqlite")
        try:
            updated = check.execute(
                "SELECT updated_at FROM tasks WHERE rowid=1"
            ).fetchone()[0]
            self.assertEqual(updated, "2026-10-25T12:00:00+00:00")
        finally:
            check.close()

    def test_legacy_one_outstanding_on_nudge_drops_follow_up_cleanly_and_dry_run_validates(
        self,
    ):
        inbox = InboxStore(self.root, write=True)
        try:
            nudge_id = inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Check weather",
                    "task": {
                        "title": "Check weather",
                        "kind": "nudge",
                        "timezone": ZONE,
                        "repeat": {"interval_days": 2, "start": DAY},
                    },
                },
                "ses_legacy",
                "add-nudge-fu",
                NOW,
            )["task_id"]
            raw = json.loads(
                inbox.db.execute(
                    "SELECT data FROM tasks WHERE id=?", (nudge_id,)
                ).fetchone()[0]
            )
            raw["follow_up"] = "one-outstanding"
            inbox.db.execute(
                "UPDATE tasks SET data=? WHERE id=?", (json.dumps(raw), nudge_id)
            )
            inbox.db.commit()
        finally:
            inbox.close()

        dcode, dry = self.run_main("migrate", "--dry-run")
        self.assertEqual(
            (dcode, dry["status"], dry["counts"]["follow_up_rewrites"]),
            (0, "dry_run", 1),
        )
        mcode, res = self.run_main("migrate", "--expect", dry["fingerprint"])
        self.assertEqual((mcode, res["status"]), (0, "migrated"))
        inbox = InboxStore(self.root, write=False)
        try:
            nudge = TaskStore(inbox).show(nudge_id)
            self.assertEqual(nudge["kind"], "nudge")
            self.assertNotIn("follow_up", nudge)
            self.assertNotIn("miss_policy", nudge["repeat"])
            self.assertFalse(is_habit(nudge))
        finally:
            inbox.close()

    def test_custom_only_account_without_inbox_sqlite_migrates_and_restores_without_deadlock(
        self,
    ):
        # Remove inbox.sqlite so only custom.sqlite exists (account that never created tasks).
        (self.root / "inbox.sqlite").unlink()
        custom = CustomStore(self.root, write=True)
        try:
            gym = custom.add(
                {
                    "title": "Evening stretch",
                    "timezone": ZONE,
                    "policy": {
                        "base": "interval_days",
                        "interval_days": 1,
                        "start": DAY,
                        "anchor": "fixed",
                        "miss_policy": "fixed",
                        "nightly": "due_only",
                    },
                },
                "ses_legacy",
                "add-stretch",
                NOW,
            )["id"]
            custom.report(
                gym,
                1,
                {"status": "done", "confirmed_completion": True},
                "ses_legacy",
                "stretch-19",
                stamp(DAY),
                DAY,
            )
        finally:
            custom.close()

        self.assertFalse((self.root / "inbox.sqlite").exists())
        code, result = self.run_main("migrate")
        self.assertEqual((code, result["status"]), (0, "migrated"), result)
        self.assertTrue((self.root / "inbox.sqlite").exists())
        self.assertFalse((self.root / "custom.sqlite").exists())
        inbox = InboxStore(self.root, write=False)
        try:
            task = TaskStore(inbox).show(gym)
            self.assertEqual(task["title"], "Evening stretch")
            self.assertTrue(is_habit(task))
        finally:
            inbox.close()

        # Restoring removes the newly created inbox.sqlite and puts custom.sqlite back.
        rcode, rres = self.run_main("restore", result["backup"])
        self.assertEqual((rcode, rres["status"]), (0, "restored"))
        self.assertFalse((self.root / "inbox.sqlite").exists())
        self.assertTrue((self.root / "custom.sqlite").exists())

    def test_open_readonly_closes_initial_connection_before_fallback(self):
        from unittest.mock import patch

        db_path = self.root / "inbox.sqlite"
        closed = []
        fallback_conns = []
        orig_connect = sqlite3.connect

        class FailingReadOnlyConn:
            def execute(self, sql):
                raise sqlite3.OperationalError("readonly wal error")

            def close(self):
                closed.append(True)

        def fake_connect(target, *args, **kwargs):
            if kwargs.get("uri"):
                return FailingReadOnlyConn()
            conn = orig_connect(target, *args, **kwargs)
            fallback_conns.append(conn)
            return conn

        with patch.object(migration.sqlite3, "connect", side_effect=fake_connect):
            conn = migration._open_readonly(db_path)
        try:
            self.assertEqual(closed, [True])
            self.assertEqual(len(fallback_conns), 1)
            self.assertEqual(conn.execute("PRAGMA query_only").fetchone()[0], 1)
        finally:
            conn.close()


if __name__ == "__main__":
    unittest.main()
