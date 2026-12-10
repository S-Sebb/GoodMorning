"""Deterministic preparation/amendments/views; no personal records or providers."""

import contextlib
import datetime as dt
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from zoneinfo import ZoneInfo

from support import TEMP_ROOT

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
from goodmorning.news import news
from goodmorning.news.news_views import report_view
from goodmorning.records import daily, workflow
from goodmorning.records.inbox_store import InboxStore, initialize
from goodmorning.runtime_files import cache_path, calendar_path, secretary_path

DAY = "2026-10-10"


class HelpersTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.env = patch.dict(os.environ, {"SECRETARY_DIR": str(self.root)}, clear=True)
        self.env.start()
        self.addCleanup(self.env.stop)
        (self.root / "profile.md").write_text(
            'city: "London, GB"\ntimezone: "Europe/London"\n'
            'news_country: "GB"\nnews_additional_countries: "CN,GB"\nsecretary_language: "English"\n'
            'secretary_tone: "Warm"\n'
        )

    def file(self, text):
        path = self.root / "daily" / (DAY + ".md")
        path.parent.mkdir(exist_ok=True)
        path.write_text(text)
        return path

    def test_capture_is_one_command_and_does_not_scan_state_or_history(self):
        initialize(self.root)
        args = [
            "--capture",
            "todo",
            "--session",
            "ses-test",
            "--request-key",
            "turn-1",
            "--input-stdin",
        ]
        outputs = []
        for _ in range(2):
            out = io.StringIO()
            with (
                patch.object(
                    workflow, "rebuild_index", side_effect=AssertionError("state scan")
                ),
                patch("sys.stdin", io.StringIO('{"raw":"Buy milk tomorrow"}')),
                contextlib.redirect_stdout(out),
            ):
                self.assertEqual(workflow.main(args), 0)
            outputs.append(json.loads(out.getvalue()))
        self.assertEqual(outputs[0]["title"], "Todo Buy milk tomorrow")
        self.assertEqual(outputs[0]["id"], outputs[1]["id"])
        self.assertTrue(outputs[1]["replayed"])
        self.assertFalse((self.root / "state.json").exists())
        self.assertFalse((self.root / "daily").exists())
        self.assertFalse((self.root / "calendar.sqlite").exists())

    def test_eureka_captures_action_words_and_requirements_as_pending_data_only(self):
        initialize(self.root)
        target = self.root / "project.py"
        target.write_text("# Existing project, not authorized for edits\n")
        raw = (
            f"Research the alternatives, then build and fix {target}.\n"
            "Use Python; deploy tomorrow and book a review at 10:00."
        )
        args = [
            "--capture",
            "eureka",
            "--session",
            "ses-test",
            "--request-key",
            "idea-actions",
            "--input-stdin",
        ]
        payload = {"raw": raw, "context": "Full requirements supplied, capture only."}
        with (
            patch.object(
                workflow, "rebuild_index", side_effect=AssertionError("state scan")
            ),
            patch("sys.stdin", io.StringIO(json.dumps(payload))),
            contextlib.redirect_stdout(io.StringIO()) as out,
        ):
            self.assertEqual(workflow.main(args), 0)
        receipt = json.loads(out.getvalue())
        self.assertTrue(receipt["saved"])
        store = InboxStore(self.root)
        self.addCleanup(store.close)
        current = store.show(receipt["id"])
        self.assertEqual(current["kind"], "idea")
        self.assertEqual(current["status"], "pending")
        self.assertEqual(store.text(receipt["id"])["text"], raw)
        self.assertEqual(
            target.read_text(), "# Existing project, not authorized for edits\n"
        )
        for name in ("state.json", "daily", "calendar.sqlite"):
            self.assertFalse((self.root / name).exists())

    def test_prepare_dates_configuration_and_missing_setup_are_local(self):
        result = workflow.prepare(self.root, "gm", DAY)
        self.assertEqual(result["yesterday"], "2026-10-09")
        self.assertEqual(result["tomorrow"], "2026-10-11")
        self.assertEqual(result["news"]["countries"], ["GB", "CN"])
        self.assertEqual(result["daily"]["sha256"], "missing")
        self.assertFalse((self.root / "state.json").exists())
        missing = self.root / "missing"
        result = workflow.prepare(missing, "todo")
        self.assertFalse(result["profile_ready"])
        self.assertEqual(result["missing_fields"][0], "secretary_language")
        self.assertFalse(missing.exists())

    def test_chat_and_capture_share_the_04_00_day_and_flag_the_hours_after_midnight(
        self,
    ):
        class Clock(dt.datetime):
            @classmethod
            def now(cls, tz=None):
                return cls.at.astimezone(tz)

        before = set(self.root.iterdir())
        with (
            patch.object(workflow.dt, "datetime", Clock),
            patch.object(
                workflow, "rebuild_index", side_effect=AssertionError("unrelated scan")
            ),
        ):
            Clock.at = dt.datetime(
                2026, 10, 31, 1, 30, tzinfo=ZoneInfo("Europe/London")
            )  # Saturday night, before 04:00
            for kind in ("secretary", "todo", "eureka"):
                result = workflow.prepare(self.root, kind, website_language="en")
                self.assertEqual(
                    (result["date"], result["after_midnight"]),
                    ("2026-10-30", "2026-10-31"),
                )
                self.assertNotIn("capture_date", result)
            self.assertEqual(result["timezone"], "Europe/London")
            self.assertEqual(
                workflow.prepare(self.root, "secretary", website_language="en")[
                    "tomorrow"
                ],
                "2026-10-31",
            )
            Clock.at = dt.datetime(2026, 10, 31, 4, 0, tzinfo=ZoneInfo("Europe/London"))
            for kind in ("secretary", "todo"):
                result = workflow.prepare(self.root, kind, website_language="en")
                self.assertEqual(result["date"], "2026-10-31")
                self.assertNotIn("after_midnight", result)
        self.assertEqual(set(self.root.iterdir()), before)

    def test_duplicate_preparation_uses_json_pointer_without_task_history_or_content_reads(
        self,
    ):
        self.file(
            f"# {DAY}\n- gm: yes (session ses-original) | answer: daily/{DAY}.gm.json\n"
        )
        payload = {
            "v": 1,
            "greeting": "Hello.",
            "opening": "Saved once.",
            "sections": [["notes", [["p", "Preserved."]]]],
        }
        (self.root / "daily" / f"{DAY}.gm.json").write_text(json.dumps(payload))
        before = set(self.root.iterdir())
        with (
            patch.object(
                workflow, "daily_show", side_effect=AssertionError("task read")
            ),
            patch.object(
                workflow, "rebuild_index", side_effect=AssertionError("history read")
            ),
        ):
            result = workflow.prepare(self.root, "gm", DAY)
        self.assertTrue(result["duplicate"])
        self.assertEqual(result["answer_file"], f"daily/{DAY}.gm.json")
        self.assertEqual(result["original_session"], "ses-original")
        self.assertNotIn("title", result)
        self.assertEqual(set(self.root.iterdir()), before)

    def test_non_english_title_is_not_guessed(self):
        profile = self.root / "profile.md"
        profile.write_text(profile.read_text().replace('"English"', '"Chinese"'))
        self.assertIsNone(workflow.prepare(self.root, "secretary", DAY)["title"])

    def test_optional_calendar_error_does_not_restart_setup_or_invent_empty_schedule(
        self,
    ):
        (self.root / "calendar.config.json").write_text("{invalid")
        result = workflow.prepare(self.root, "gm", DAY)
        self.assertTrue(result["ready"])
        self.assertIsNone(result["paths"]["calendar_db"])
        self.assertIn("calendar_configuration", result)

    def test_prepare_does_not_read_snapshot_bodies_or_scan_the_calendar(self):
        from goodmorning.records import state

        self.file(f"# {DAY}\n- gm: no\n")
        with (
            patch.object(
                state, "stat_answer", side_effect=AssertionError("snapshot body")
            ),
            patch.object(
                state, "calendar_stats", side_effect=AssertionError("calendar scan")
            ),
        ):
            self.assertTrue(workflow.prepare(self.root, "gm", DAY)["ready"])

    def test_daily_add_preserves_completed_tasks_run_lines_and_unrelated_work(self):
        original = f"# {DAY}\n- gm: yes (session first)\n\n## must-do\n- [x] Existing task\n\n## notes\nPrivate unrelated prose\n"
        path = self.file(original)
        digest = daily.show(self.root, DAY)["sha256"]
        daily.amend(
            self.root,
            DAY,
            digest,
            {"tasks": {"must-do": [{"text": "Existing task"}, {"text": "New task"}]}},
        )
        text = path.read_text()
        self.assertIn("- [x] Existing task", text)
        self.assertEqual(text.count("Existing task"), 1)
        self.assertIn("- [ ] New task", text)
        self.assertIn("- gm: yes (session first)", text)
        self.assertIn("## notes\nPrivate unrelated prose\n", text)
        self.assertFalse((path.parent / (DAY + ".gm.md")).exists())

    def test_daily_completion_requires_confirmation_and_current_hash(self):
        path = self.file(f"# {DAY}\n## must-do\n- [ ] A\n- [ ] B\n")
        view = daily.show(self.root, DAY)
        first = view["tasks"][0]["id"]
        with self.assertRaisesRegex(ValueError, "confirmation_required"):
            daily.amend(self.root, DAY, view["sha256"], {"complete": [first]})
        daily.amend(
            self.root,
            DAY,
            view["sha256"],
            {"complete": [first], "confirmed_completion": True},
        )
        self.assertIn("- [x] A", path.read_text())
        self.assertIn("- [ ] B", path.read_text())
        with self.assertRaisesRegex(ValueError, "write_conflict"):
            daily.amend(
                self.root, DAY, view["sha256"], {"append": {"feedback": ["stale"]}}
            )

    def test_daily_ref_deduplicates_changed_reminder_without_overwriting_completion(
        self,
    ):
        ref = "ib_0123456789abcdef"
        self.file(
            f"# {DAY}\n## must-do\n- [x] Original reminder <!-- inbox:{ref} -->\n"
        )
        view = daily.show(self.root, DAY)
        receipt = daily.amend(
            self.root,
            DAY,
            view["sha256"],
            {"tasks": {"must-do": [{"text": "Changed reminder", "ref": ref}]}},
        )
        self.assertFalse(receipt["changed"])
        text = (self.root / "daily" / (DAY + ".md")).read_text()
        self.assertIn(f"- [x] Original reminder <!-- inbox:{ref} -->", text)
        self.assertNotIn("Changed reminder", text)

    def test_flexible_checklist_uses_exact_completion_and_cross_group_deduplication(
        self,
    ):
        path = self.file(f"# {DAY}\n## must-do\n- [x] Important task\n")
        daily.amend(
            self.root,
            DAY,
            daily.show(self.root, DAY)["sha256"],
            {
                "tasks": {
                    "flexible": [{"text": "Important task"}, {"text": "Untimed task"}]
                }
            },
        )
        view = daily.show(self.root, DAY)
        self.assertEqual(len(view["tasks"]), 2)
        task = next(t for t in view["tasks"] if t["section"] == "flexible")
        with self.assertRaisesRegex(ValueError, "confirmation_required"):
            daily.amend(self.root, DAY, view["sha256"], {"complete": [task["id"]]})
        for mode in ("append", "replace"):
            with self.assertRaisesRegex(ValueError, "unsupported section"):
                daily.amend(
                    self.root,
                    DAY,
                    view["sha256"],
                    {mode: {"flexible": ["Do not erase task states"]}},
                )
        daily.amend(
            self.root,
            DAY,
            view["sha256"],
            {"complete": [task["id"]], "confirmed_completion": True},
        )
        self.assertIn("- [x] Untimed task", path.read_text())
        self.assertEqual(path.read_text().count("Important task"), 1)

    def test_daily_updates_are_exact_noops_not_duplicate_diary_entries(self):
        payload = {
            "append": {"feedback": ["User reported a blocker."]},
            "tasks": {"nice-to-do": [{"text": "Optional reading"}]},
        }
        daily.amend(self.root, DAY, "missing", payload)
        view = daily.show(self.root, DAY)
        second = daily.amend(self.root, DAY, view["sha256"], payload)
        self.assertFalse(second["changed"])
        self.assertEqual(second["sha256"], view["sha256"])

    def test_daily_fenced_examples_are_untouched_and_secret_payload_refused(self):
        path = self.file(
            f"# {DAY}\n```text\n## must-do\n- [ ] Example\n```\n## must-do\n- [ ] Real task\n"
        )
        view = daily.show(self.root, DAY)
        self.assertEqual(len(view["tasks"]), 1)
        daily.amend(
            self.root,
            DAY,
            view["sha256"],
            {"complete": [view["tasks"][0]["id"]], "confirmed_completion": True},
        )
        self.assertIn("- [ ] Example", path.read_text())
        with self.assertRaisesRegex(ValueError, "protected_input"):
            daily.amend(
                self.root,
                DAY,
                daily.show(self.root, DAY)["sha256"],
                {"append": {"progress": ["token=secret"]}},
            )

    def test_daily_pages_flag_long_text_and_preserve_exact_section(self):
        self.file(
            f"# {DAY}\n## must-do\n" + "- [ ] " + "Long task " * 100 + "\n- [ ] Other\n"
        )
        page = daily.show(self.root, DAY, limit=1)
        self.assertTrue(page["tasks"][0]["text_truncated"])
        self.assertEqual(page["next_offset"], 1)
        self.assertGreater(
            daily.show(self.root, DAY, section="must-do")["total_chars"], 1000
        )

    def test_runtime_defaults_ignore_current_checkout_and_expand_home(self):
        with patch.dict(
            os.environ,
            {
                "HOME": str(self.root),
                "SECRETARY_DIR": "~/chosen",
                "GM_CACHE_DIR": "~/cache",
            },
            clear=True,
        ):
            self.assertEqual(secretary_path(), self.root / "chosen")
            self.assertEqual(cache_path(), self.root / "cache")
            self.assertEqual(news.parse_args([]).cache_dir, str(self.root / "cache"))

    def test_configured_calendar_path_is_shared_by_state_and_workflow(self):
        path = self.root / "chosen.sqlite"
        (self.root / "calendar.config.json").write_text(
            json.dumps({"calendar_db": str(path)})
        )
        self.assertEqual(calendar_path(self.root), path)
        self.assertEqual(
            workflow.prepare(self.root, "secretary", DAY)["paths"]["calendar_db"],
            str(path),
        )

    def test_secretary_context_returns_bounded_active_working_set(self):
        from goodmorning.calendar.calendar_store import CalendarStore
        from goodmorning.records.inbox_store import InboxStore, initialize
        from goodmorning.records.task_store import TaskStore

        initialize(self.root)
        store = InboxStore(self.root, write=True)
        try:
            store.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Open task",
                    "summary": "Open task",
                    "task": {
                        "title": "Open task",
                        "planned_date": DAY,
                        "project": "Atlas",
                        "time_of_day": "09:00",
                    },
                },
                "ses-1",
                "k-open",
                f"{DAY}T08:00:00+00:00",
            )
            done_receipt = store.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Done task",
                    "summary": "Done task",
                    "task": {"title": "Done task"},
                },
                "ses-1",
                "k-done",
                f"{DAY}T08:01:00+00:00",
            )
            TaskStore(store).mutate(
                done_receipt["task_id"],
                1,
                {"status": "done", "confirmed_completion": True},
                "ses-1",
                "k-done-2",
                f"{DAY}T08:02:00+00:00",
            )
            store.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Ref note",
                    "summary": "Ref note",
                    "task": {
                        "title": "Ref note",
                        "kind": "reference",
                        "trigger": "when low",
                        "detail": "Buy X",
                    },
                },
                "ses-1",
                "k-ref",
                f"{DAY}T08:03:00+00:00",
            )
            store.mutate(
                "add",
                {
                    "kind": "event_proposal",
                    "raw": "Dentist TBC",
                    "summary": "Dentist",
                    "draft": {
                        "title": "Dentist",
                        "date": DAY,
                        "timezone": "UTC",
                        "location": "Clinic",
                        "confirmed_day": True,
                    },
                },
                "ses-1",
                "k-draft",
                f"{DAY}T08:04:00+00:00",
            )
            store.mutate(
                "add",
                {
                    "kind": "idea",
                    "raw": "Mood chart",
                    "summary": "Mood chart",
                    "project": "Atlas",
                },
                "ses-1",
                "k-idea",
                f"{DAY}T08:05:00+00:00",
            )
        finally:
            store.close()

        cal = CalendarStore(str(self.root / "calendar.sqlite"))
        try:
            cal.add(
                {
                    "subject": "Team sync",
                    "start": f"{DAY}T10:00:00+00:00",
                    "end": f"{DAY}T11:00:00+00:00",
                    "location": "Room A",
                },
                actor="ses-1",
            )
            cal.add(
                {
                    "subject": "Far event",
                    "start": "2026-11-30T10:00:00+00:00",
                    "end": "2026-11-30T11:00:00+00:00",
                },
                actor="ses-1",
            )
        finally:
            cal.close()

        ctx = workflow.secretary_context(self.root, today=DAY, website_language="en")
        self.assertTrue(ctx["ready"])
        self.assertNotIn("inbox", ctx)
        self.assertEqual(
            [t["title"] for t in ctx["active_tasks"]["items"]], ["Open task"]
        )
        self.assertEqual(ctx["active_tasks"]["items"][0]["time_of_day"], "09:00")
        self.assertEqual([r["title"] for r in ctx["references"]], ["Ref note"])
        self.assertEqual(
            [d["title"] for d in ctx["event_drafts"]["items"]], ["Dentist"]
        )
        self.assertTrue(ctx["event_drafts"]["items"][0]["confirmed_day"])
        self.assertEqual(
            [i["summary"] for i in ctx["pending_ideas"]["items"]], ["Mood chart"]
        )
        self.assertEqual(
            [e["subject"] for e in ctx["calendar_upcoming"]["items"]], ["Team sync"]
        )

    def test_secretary_context_enforces_byte_budget_and_handles_missing_profile_or_bad_calendar(
        self,
    ):
        from goodmorning.records.inbox_store import InboxStore, initialize

        missing = self.root / "empty"
        missing.mkdir()
        unready = workflow.secretary_context(missing, today=DAY, website_language="en")
        self.assertFalse(unready["profile_ready"])

        initialize(self.root)
        store = InboxStore(self.root, write=True)
        try:
            for idx in range(40):
                store.mutate(
                    "add",
                    {
                        "kind": "todo",
                        "raw": f"Task number {idx} " + "x" * 60,
                        "summary": f"Task number {idx} " + "x" * 60,
                        "task": {
                            "title": f"Task number {idx} " + "x" * 60,
                            "project": "Atlas",
                        },
                    },
                    "ses-1",
                    f"k-bulk-{idx}",
                    f"{DAY}T08:00:00+00:00",
                )
        finally:
            store.close()
        (self.root / "calendar.sqlite").write_text("not a sqlite db")

        ctx = workflow.secretary_context(
            self.root, today=DAY, website_language="en", max_bytes=2500
        )
        encoded = json.dumps(
            ctx, ensure_ascii=False, sort_keys=True, separators=(",", ":")
        ).encode("utf-8")
        self.assertLessEqual(len(encoded), 2500)
        self.assertTrue(ctx["active_tasks"]["truncated"])
        self.assertEqual(ctx["active_tasks"]["total"], 40)
        self.assertLess(len(ctx["active_tasks"]["items"]), 40)
        self.assertEqual(ctx["calendar_upcoming"], {"error": "calendar_unavailable"})

    def test_secretary_context_preserves_calendar_on_corrupt_inbox_and_handles_v1_and_cjk_memory(
        self,
    ):
        import sqlite3

        from goodmorning.calendar.calendar_store import CalendarStore
        from goodmorning.records import memory
        from goodmorning.records.inbox_store import InboxStore, initialize

        # 1. Corrupt inbox.sqlite still returns healthy calendar and memory.
        cal = CalendarStore(str(self.root / "calendar.sqlite"))
        try:
            cal.add(
                {
                    "subject": "Healthy event",
                    "start": f"{DAY}T10:00:00+00:00",
                    "end": f"{DAY}T11:00:00+00:00",
                },
                actor="ses-1",
            )
        finally:
            cal.close()
        (self.root / "inbox.sqlite").write_text("not a sqlite db")
        corrupt = workflow.secretary_context(
            self.root, today=DAY, website_language="en"
        )
        self.assertTrue(corrupt["ready"])
        self.assertEqual(corrupt["active_tasks"], {"error": "inbox_unavailable"})
        self.assertEqual(
            [e["subject"] for e in corrupt["calendar_upcoming"]["items"]],
            ["Healthy event"],
        )

        # 2. Legacy v1 inbox preserves inbox entries instead of reporting 0 active tasks.
        v1_dir = self.root / "v1"
        v1_dir.mkdir()
        (v1_dir / "profile.md").write_text((self.root / "profile.md").read_text())
        con = sqlite3.connect(v1_dir / "inbox.sqlite")
        try:
            con.executescript(
                """
                CREATE TABLE entries (
                    seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT UNIQUE NOT NULL,
                    revision INTEGER NOT NULL, kind TEXT NOT NULL, status TEXT NOT NULL,
                    project TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
                    raw TEXT NOT NULL, summary TEXT NOT NULL, context TEXT NOT NULL,
                    questions TEXT NOT NULL, needs_review INTEGER NOT NULL DEFAULT 0,
                    reviewed_event INTEGER NOT NULL DEFAULT 0, review_after TEXT NOT NULL DEFAULT ''
                );
                CREATE TABLE events (
                    seq INTEGER PRIMARY KEY AUTOINCREMENT, entry_id TEXT NOT NULL,
                    revision INTEGER NOT NULL, action TEXT NOT NULL, created_at TEXT NOT NULL,
                    session TEXT NOT NULL, detail TEXT NOT NULL, changes TEXT NOT NULL,
                    request_key TEXT UNIQUE NOT NULL, fingerprint TEXT NOT NULL, receipt TEXT NOT NULL
                );
                INSERT INTO entries VALUES (1,'ib_v1',1,'todo','pending','','2026-10-01T08:00:00+00:00',
                    '2026-10-01T08:00:00+00:00','Send report','Send report','','[]',0,0,'');
                PRAGMA user_version=1;
                """
            )
        finally:
            con.close()
        v1_ctx = workflow.secretary_context(v1_dir, today=DAY, website_language="en")
        self.assertEqual(v1_ctx["document_version"], 1)
        self.assertEqual(v1_ctx["active_tasks"]["error"], "v1_store_use_inbox")
        self.assertEqual(v1_ctx["inbox"]["items"][0]["summary"], "Send report")

        # 3. Large zh-CN memory (~4,000 CJK chars) is omitted cleanly without wiping tasks or exceeding cap;
        #    needs_review closed ideas and pending project_update entries stay visible.
        cjk_dir = self.root / "cjk"
        cjk_dir.mkdir()
        (cjk_dir / "profile.md").write_text((self.root / "profile.md").read_text())
        initialize(cjk_dir)
        store = InboxStore(cjk_dir, write=True)
        try:
            for idx in range(5):
                store.mutate(
                    "add",
                    {
                        "kind": "todo",
                        "raw": f"Keep task {idx}",
                        "summary": f"Keep task {idx}",
                        "task": {"title": f"Keep task {idx}"},
                    },
                    "ses-1",
                    f"k-cjk-{idx}",
                    f"{DAY}T08:00:00+00:00",
                )
            idea = store.mutate(
                "add",
                {"kind": "idea", "raw": "Old idea", "summary": "Old idea"},
                "ses-1",
                "k-idea-close",
                f"{DAY}T08:01:00+00:00",
            )
            store.mutate(
                "update",
                {"status": "done", "reviewed": True},
                "ses-1",
                "k-idea-close-2",
                f"{DAY}T08:02:00+00:00",
                identifier=idea["id"],
                revision=1,
            )
            store.mutate(
                "append",
                {"detail": "Follow-up after closing"},
                "ses-1",
                "k-idea-close-3",
                f"{DAY}T08:03:00+00:00",
                identifier=idea["id"],
            )
            store.mutate(
                "add",
                {
                    "kind": "project_update",
                    "raw": "Atlas milestone moved",
                    "summary": "Atlas milestone moved",
                    "project": "Atlas",
                },
                "ses-1",
                "k-proj-upd",
                f"{DAY}T08:04:00+00:00",
            )
        finally:
            store.close()
        memory.change(
            cjk_dir,
            memory.load(cjk_dir)["revision"],
            note={"life": "你" * 3900},
        )
        cjk_ctx = workflow.secretary_context(
            cjk_dir, today=DAY, website_language="zh-CN"
        )
        raw_bytes = json.dumps(
            cjk_ctx, ensure_ascii=False, sort_keys=True, separators=(",", ":")
        ).encode("utf-8")
        self.assertLessEqual(len(raw_bytes), workflow.SECRETARY_CONTEXT_MAX_BYTES)
        self.assertTrue(cjk_ctx["memory"]["omitted"])
        self.assertNotIn("note", cjk_ctx["memory"])
        self.assertEqual(len(cjk_ctx["active_tasks"]["items"]), 5)
        self.assertEqual(
            [i["summary"] for i in cjk_ctx["pending_ideas"]["items"]], ["Old idea"]
        )
        self.assertTrue(cjk_ctx["pending_ideas"]["items"][0]["needs_review"])
        self.assertEqual(
            [a["summary"] for a in cjk_ctx["inbox_attention"]["items"]],
            ["Atlas milestone moved"],
        )

    def test_secretary_context_ignores_process_calendar_env_and_tracks_truncation_and_large_profile(
        self,
    ):
        from goodmorning.calendar.calendar_store import CalendarStore
        from goodmorning.records.inbox_store import InboxStore, initialize

        # 1. Process-wide CALENDAR_DB_PATH pointing to another account's DB is ignored.
        other_cal_path = self.root / "other-account-calendar.sqlite"
        other_cal = CalendarStore(str(other_cal_path))
        try:
            other_cal.add(
                {
                    "subject": "Secret other-account meeting",
                    "start": f"{DAY}T10:00:00+00:00",
                    "end": f"{DAY}T11:00:00+00:00",
                },
                actor="ses-other",
            )
        finally:
            other_cal.close()

        acct_dir = self.root / "acct"
        acct_dir.mkdir()
        (acct_dir / "profile.md").write_text((self.root / "profile.md").read_text())
        own_cal = CalendarStore(str(acct_dir / "calendar.sqlite"))
        try:
            own_cal.add(
                {
                    "subject": "Own account event",
                    "start": f"{DAY}T14:00:00+00:00",
                    "end": f"{DAY}T15:00:00+00:00",
                },
                actor="ses-own",
            )
        finally:
            own_cal.close()

        with patch.dict(os.environ, {"CALENDAR_DB_PATH": str(other_cal_path)}):
            ctx = workflow.secretary_context(acct_dir, today=DAY, website_language="en")
        self.assertEqual(
            [e["subject"] for e in ctx["calendar_upcoming"]["items"]],
            ["Own account event"],
        )
        self.assertEqual(ctx["paths"]["calendar_db"], str(acct_dir / "calendar.sqlite"))

        # Symlinked calendar.sqlite inside runtime is refused.
        sym_dir = self.root / "sym"
        sym_dir.mkdir()
        (sym_dir / "profile.md").write_text((self.root / "profile.md").read_text())
        (sym_dir / "calendar.sqlite").symlink_to(other_cal_path)
        sym_ctx = workflow.secretary_context(sym_dir, today=DAY, website_language="en")
        self.assertEqual(
            sym_ctx["calendar_upcoming"], {"error": "calendar_unavailable"}
        )
        self.assertIsNone(sym_ctx["paths"]["calendar_db"])

        # 2. >50 open references and >50 open habits explicitly mark truncated.
        big_dir = self.root / "big"
        big_dir.mkdir()
        (big_dir / "profile.md").write_text((self.root / "profile.md").read_text())
        initialize(big_dir)
        store = InboxStore(big_dir, write=True)
        try:
            for idx in range(52):
                store.mutate(
                    "add",
                    {
                        "kind": "todo",
                        "raw": f"Ref {idx}",
                        "summary": f"Ref {idx}",
                        "task": {
                            "title": f"Ref {idx}",
                            "kind": "reference",
                            "trigger": f"trigger {idx}",
                            "detail": "info",
                        },
                    },
                    "ses-1",
                    f"k-ref-{idx}",
                    f"{DAY}T08:00:00+00:00",
                )
            for idx in range(52):
                store.mutate(
                    "add",
                    {
                        "kind": "todo",
                        "raw": f"Habit {idx}",
                        "summary": f"Habit {idx}",
                        "task": {
                            "title": f"Habit {idx}",
                            "timezone": "UTC",
                            "repeat": {"weekdays": [0], "start": DAY},
                            "habit": True,
                        },
                    },
                    "ses-1",
                    f"k-hab-{idx}",
                    f"{DAY}T08:00:00+00:00",
                )
        finally:
            store.close()
        big_ctx = workflow.secretary_context(
            big_dir, today=DAY, website_language="en", max_bytes=30000
        )
        self.assertEqual(len(big_ctx["references"]), 50)
        self.assertTrue(big_ctx["references_truncated"])
        self.assertNotIn("habits", big_ctx)
        self.assertNotIn("custom", big_ctx)
        self.assertEqual(len(big_ctx["active_tasks"]["items"]), 50)
        self.assertTrue(big_ctx["active_tasks"]["truncated"])
        self.assertTrue(all(t.get("habit") for t in big_ctx["active_tasks"]["items"]))

        # Tight byte cap trimming references and active_tasks marks them truncated too.
        tight_ctx = workflow.secretary_context(
            big_dir, today=DAY, website_language="en", max_bytes=1600
        )
        tight_bytes = json.dumps(
            tight_ctx, ensure_ascii=False, sort_keys=True, separators=(",", ":")
        ).encode("utf-8")
        self.assertLessEqual(len(tight_bytes), 1600)
        self.assertTrue(tight_ctx.get("references_truncated"))
        self.assertTrue(tight_ctx["active_tasks"]["truncated"])

        # 3. Oversized profile fields stay strictly <= 12,000 UTF-8 bytes.
        prof_dir = self.root / "large-profile"
        prof_dir.mkdir()
        (prof_dir / "profile.md").write_text(
            (self.root / "profile.md").read_text()
            + f'special_needs: "{"备注" * 4500}"\n'
            + f'occupations: "{"Engineer " * 1200}"\n'
        )
        prof_ctx = workflow.secretary_context(
            prof_dir, today=DAY, website_language="zh-CN"
        )
        prof_bytes = json.dumps(
            prof_ctx, ensure_ascii=False, sort_keys=True, separators=(",", ":")
        ).encode("utf-8")
        self.assertLessEqual(len(prof_bytes), workflow.SECRETARY_CONTEXT_MAX_BYTES)
        self.assertTrue(prof_ctx.get("profile_truncated"))


class NewsViewTests(unittest.TestCase):
    def payload(self):
        stories = [
            {
                "date": "2026-10-09",
                "section": section,
                "title": "Important AI event" if section == "ai" else "Important event",
                "summary": "Evidence and uncertainty.",
                "links": [
                    {"source": "Synthetic", "url": "https://example.invalid/" + section}
                ],
            }
            for section in ("ai", "major", "national")
        ]
        return {
            "since": "2026-10-08",
            "until": "2026-10-09",
            "country": "GB",
            "timezone": "UTC",
            "stories": stories,
            "candidates": stories,
            "failures": ["Material coverage warning"],
            "source_status": ["diagnostics" * 200],
        }

    def test_stories_view_keeps_all_selected_evidence_and_warnings_not_candidates(self):
        payload = self.payload()
        result = report_view(payload)
        self.assertEqual(result["stories"], payload["stories"])
        self.assertEqual(result["failures"], payload["failures"])
        self.assertNotIn("candidates", result)
        self.assertNotIn("source_status", result)

    def test_candidate_pages_return_complete_evidence(self):
        payload = self.payload()
        first = report_view(payload, "candidates", limit=2)
        last = report_view(payload, "candidates", offset=first["next_offset"], limit=2)
        self.assertEqual(
            first["candidates"] + last["candidates"], payload["candidates"]
        )
        self.assertIsNone(last["next_offset"])


if __name__ == "__main__":
    unittest.main()
