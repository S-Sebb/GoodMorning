"""Code-led website setup with synthetic runtimes: consent, steps, quotes, saves and receipts. No model."""

import io
import json
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

from support import TEMP_ROOT

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning import setup_flow, weather
from goodmorning.runtime_files import profile_fields, set_profile_fields

CHAT, SESSION = "a" * 32, "ses_setup"
READY = {
    "city": "Edinburgh, Scotland, GB",
    "region": "global",
    "timezone": "Europe/London",
    "news_country": "GB",
    "secretary_name": "Pip",
    "holiday_countries": "GB-SCT",
}


class SetupFlowTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "browser-chats").mkdir()
        self.said(
            "Call yourself Pip. I am Sam, born 03-14, and I live in Edinburgh, UK."
        )
        places = patch.object(weather, "openmeteo_geocode", return_value={})
        self.geocode = places.start()
        self.addCleanup(places.stop)

    def said(self, *texts, language="en", answers=()):
        turns = [
            {"id": str(index), "text": text, "language": language}
            for index, text in enumerate(texts)
        ]
        questions = [
            {
                "id": "q" + str(index),
                "answer": answer,
                "form": {"setup": "consent" if "consent" in answer else None},
            }
            for index, answer in enumerate(answers)
        ]
        (self.root / "browser-chats" / "chats.json").write_text(
            json.dumps(
                {
                    CHAT: {
                        "id": CHAT,
                        "mode": "initialize",
                        "session": SESSION,
                        "turns": turns,
                        "questions": questions,
                    }
                }
            )
        )

    def ready(self, **fields):
        setup_flow.agree(self.root, CHAT)
        if fields:
            set_profile_fields(self.root, fields)
        return setup_flow.begin(self.root, CHAT)

    def run_command(self, action, payload=None):
        output = io.StringIO()
        with redirect_stdout(output):
            code = setup_flow.command(
                self.root,
                SESSION,
                action,
                None if payload is None else json.dumps(payload),
            )
        return code, json.loads(output.getvalue())

    def answer(self, step, values=None, quotes=None, **extra):
        return self.run_command(
            "answer",
            {
                "step": step,
                "values": values or {},
                **({"quotes": quotes} if quotes else {}),
                **extra,
            },
        )

    def test_consent_creates_only_missing_storage_and_keeps_records(self):
        self.assertFalse(setup_flow.consented(self.root))
        (self.root / "profile.md").write_text("city: Leeds\n")
        self.assertTrue(
            setup_flow.consented(self.root),
            "an existing profile predates the consent record",
        )
        setup_flow.agree(self.root, CHAT)
        self.assertEqual((self.root / "profile.md").read_text(), "city: Leeds\n")
        for name in ("daily", "calendar.sqlite", "inbox.sqlite", "setup-consent.json"):
            self.assertTrue((self.root / name).exists(), name)
        self.assertFalse(
            (self.root / "projects").exists(), "projects live in memory, not folders"
        )

    def test_a_new_setup_walks_every_step_in_order_and_saves_each_one(self):
        self.ready()
        code, receipt = self.run_command("next")
        self.assertEqual(
            (code, receipt["setup"]["step"], receipt["setup"]["mode"]),
            (0, "secretary_name", "new"),
        )
        self.assertIn("read no docs", receipt["contract"])
        self.assertIn(
            "--session ses_setup answer --input-stdin",
            receipt["next"]["answer"]["command"],
        )
        _, result = self.answer(
            "secretary_name",
            {"secretary_name": "Pip"},
            {"secretary_name": "Call yourself Pip"},
        )
        self.assertEqual(
            (result["changed"], result["setup"]["step"]),
            ({"secretary_name": "Pip"}, "user_name"),
        )
        self.assertEqual(
            profile_fields(self.root)["secretary_name"],
            "Pip",
            "saved at the end of its step",
        )
        # Values the user already gave for later steps are saved now and kept there.
        _, result = self.answer(
            "user_name",
            {"user_name": "Sam", "birthday": "03-14"},
            {"user_name": "I am Sam", "birthday": "born 03-14"},
        )
        self.assertEqual(result["setup"]["step"], "birthday")
        self.assertEqual(result["saved"], {"birthday": "03-14"})
        self.answer("birthday", quote="born 03-14")
        # Gender is a choice code saves; anything else is refused.
        gender = setup_flow.fallback(self.root, CHAT)
        self.assertEqual(
            [option["value"] for option in gender["fields"][0]["options"]],
            ["woman", "man", "unspecified"],
        )
        self.assertFalse(gender["fields"][0].get("custom"))
        self.assertEqual(
            self.answer("gender", {"gender": "female"}, {"gender": "I am Sam"})[1][
                "error"
            ],
            "invalid_value",
        )
        self.assertTrue(
            setup_flow.apply_form(
                self.root, CHAT, {"form": gender}, {"gender": "woman"}
            )
        )
        self.assertEqual(profile_fields(self.root)["gender"], "woman")
        location = {
            "city": "Edinburgh, Scotland, GB",
            "region": "global",
            "timezone": "Europe/London",
        }
        # A city the weather service cannot place is never saved; an unreachable service does not block setup.
        self.geocode.side_effect = weather.PlaceError(
            "city is ambiguous; specify country/region or verified coordinates"
        )
        _, result = self.answer("location", location, {"city": "Edinburgh, UK"})
        self.assertEqual(result["error"], "city_unresolved")
        self.assertEqual(profile_fields(self.root)["city"], "")
        self.geocode.side_effect = weather.WeatherError(
            "network unavailable or timed out"
        )
        _, result = self.answer("location", location, {"city": "Edinburgh, UK"})
        self.assertEqual(result["setup"]["step"], "rhythm")
        self.geocode.assert_called_with("Edinburgh, Scotland, GB", 10)
        for step in ("rhythm", "about"):
            self.answer(step, quote="I am Sam")
        self.answer("news", {"news_country": "gb"}, {"news_country": "Edinburgh, UK"})
        with patch.object(
            setup_flow,
            "verify",
            return_value={"weather": {"status": "verified", "result": {"aqi": 1}}},
        ) as verify:
            _, result = self.answer(
                "holidays",
                {"holiday_countries": "gb-sct"},
                {"holiday_countries": "Edinburgh"},
            )
        verify.assert_called_once()
        self.assertEqual(result["next"]["action"], "finish")
        self.assertEqual(result["next"]["checks"], {"weather": {"status": "verified"}})
        self.assertEqual(result["next"]["saved"]["holiday_countries"], "GB-SCT")
        self.assertEqual(self.run_command("next")[1]["next"]["action"], "done")
        self.assertTrue(
            (self.root / "state.json").exists() or any(self.root.glob("state*")),
            "the state index is rebuilt",
        )
        self.assertIn("Secretary chat", setup_flow.hint(self.root, CHAT))
        self.assertIsNone(
            setup_flow.hint(self.root, CHAT), "the more-features note appears once"
        )

    def test_values_need_the_users_own_words_and_the_current_step(self):
        self.ready()
        code, result = self.answer(
            "secretary_name", {"secretary_name": "Nova"}, {"secretary_name": "Nova"}
        )
        self.assertEqual((code, result["error"]), (1, "unquoted"))
        self.assertEqual(
            self.answer("user_name", {"user_name": "Sam"}, {"user_name": "Sam"})[1][
                "error"
            ],
            "wrong_step",
        )
        self.assertEqual(
            self.answer("secretary_name")[1]["error"],
            "unquoted",
            "skipping needs the user's words too",
        )
        self.assertEqual(
            self.answer(
                "secretary_name", {"secretary_name": "Nova"}, {"secretary_name": "Pip"}
            )[1]["error"],
            "unquoted",
        )
        self.assertEqual(
            self.answer("secretary_name", {"mood": "x"}, {"mood": "Pip"})[1]["error"],
            "invalid_field",
        )
        self.assertNotIn(
            "secretary_name",
            {key for key, value in profile_fields(self.root).items() if value},
        )
        # A form answer counts as the user's words.
        self.said("Hello", answers=[{"secretary_name": "Nova"}])
        self.assertEqual(
            self.answer(
                "secretary_name", {"secretary_name": "Nova"}, {"secretary_name": "nova"}
            )[0],
            0,
        )

    def test_a_quote_is_a_meaningful_part_or_a_whole_message(self):
        self.ready()
        self.said(
            "Call yourself Pip. I am Sam, born 03-14.",
            "是的，生日是三月十四",
            language="zh-CN",
            answers=[{"user_name": "满"}],
        )
        words = setup_flow.user_words(self.root, CHAT)
        for quote in ("a", "Pi", "是", "3", ""):
            with self.subTest(quote=quote):
                self.assertFalse(
                    setup_flow.quoted(words, quote),
                    "a trivial fragment matches almost any chat",
                )
        for quote in ("Pip", "born 03-14", "三月", "生日是三月十四", "满"):
            with self.subTest(quote=quote):
                self.assertTrue(setup_flow.quoted(words, quote))
        # A one-character Chinese name typed alone is the user's whole answer.
        state = setup_flow.load(self.root, CHAT)
        state["done"] = ["secretary_name"]
        setup_flow.store(self.root, CHAT, state)
        self.assertEqual(
            self.answer("user_name", {"user_name": "满"}, {"user_name": "满"})[1][
                "changed"
            ],
            {"user_name": "满"},
        )
        # Keeping or skipping needs a meaningful quote too.
        self.assertEqual(self.answer("birthday", quote="是")[1]["error"], "unquoted")
        self.assertEqual(
            self.answer("birthday", quote="是的")[1]["setup"]["step"], "gender"
        )
        # Code's own words never stand in for the user's: the Initialize button, consent, keep and skip choices.
        self.said(
            "请和我一起开始初始化流程。",
            language="zh-CN",
            answers=[{"consent": "agree"}, {"city": "keep"}, {"user_name": "skip"}],
        )
        self.assertEqual(setup_flow.user_words(self.root, CHAT), [])
        for quote in ("请和我一起开始初始化流程", "keep", "agree"):
            with self.subTest(quote=quote):
                self.assertEqual(
                    self.answer("gender", quote=quote)[1]["error"], "unquoted"
                )

    def test_values_follow_each_settings_rules(self):
        self.ready()
        self.said(
            "Name: " + "x" * 40,
            "birthday 1990-03-14",
            "Paris",
            "Mars/Base",
            "Japan news",
            "Narnia holidays",
        )
        cases = [
            (
                "secretary_name",
                {"secretary_name": "x" * 40},
                {"secretary_name": "x" * 40},
            ),
            ("secretary_name", {"birthday": "1990-03-14"}, {"birthday": "1990-03-14"}),
            (
                "secretary_name",
                {"city": "Paris", "region": "global", "timezone": "Mars/Base"},
                {"city": "Paris"},
            ),
            ("secretary_name", {"news_country": "JP"}, {"news_country": "Japan news"}),
            (
                "secretary_name",
                {"holiday_countries": "NARNIA"},
                {"holiday_countries": "Narnia"},
            ),
        ]
        for step, values, quotes in cases:
            with self.subTest(values=values):
                self.assertEqual(
                    self.answer(step, values, quotes)[1]["error"], "invalid_value"
                )
        self.assertEqual(setup_flow.load(self.root, CHAT)["done"], [])

    def test_required_steps_cannot_be_skipped_and_a_review_can_keep_everything(self):
        self.ready()
        state = setup_flow.load(self.root, CHAT)
        state["done"] = list(setup_flow.STEPS[: setup_flow.STEPS.index("location")])
        setup_flow.store(self.root, CHAT, state)
        self.assertEqual(
            self.answer("location", quote="I am Sam")[1]["error"], "required"
        )
        self.assertEqual(
            self.answer("location", keep_all=True, quote="I am Sam")[1]["error"],
            "invalid_keep_all",
        )

        review = "b" * 32
        (self.root / "browser-chats" / "chats.json").write_text(
            json.dumps(
                {
                    review: {
                        "id": review,
                        "mode": "initialize",
                        "session": SESSION,
                        "turns": [{"text": "Keep it all", "language": "en"}],
                    }
                }
            )
        )
        set_profile_fields(self.root, READY)
        self.assertEqual(setup_flow.begin(self.root, review)["mode"], "review")
        before = (self.root / "profile.md").read_text()
        with patch.object(setup_flow, "verify") as verify:
            _, result = self.answer(
                "secretary_name", keep_all=True, quote="keep it all"
            )
        verify.assert_not_called()  # Nothing about the place or news changed.
        self.assertEqual(
            (
                result["next"]["action"],
                result["next"]["saved"],
                result["next"]["checks"],
            ),
            ("finish", {}, None),
        )
        self.assertEqual(
            (self.root / "profile.md").read_text(), before, "keeping writes nothing"
        )

    def test_a_change_made_elsewhere_after_asking_is_not_overwritten(self):
        self.ready()
        question = setup_flow.fallback(self.root, CHAT, record=False)
        setup_flow.posted(self.root, CHAT, question)
        set_profile_fields(
            self.root, {"secretary_name": "Aria"}
        )  # Saved on About me meanwhile.
        _, result = self.answer(
            "secretary_name", {"secretary_name": "Pip"}, {"secretary_name": "Pip"}
        )
        self.assertEqual(result["error"], "changed_elsewhere")
        self.assertEqual(profile_fields(self.root)["secretary_name"], "Aria")

    def test_cross_step_change_made_elsewhere_is_detected_and_verify_runs_outside_lock(
        self,
    ):
        import fcntl

        self.ready()
        question = setup_flow.fallback(self.root, CHAT, record=False)
        setup_flow.posted(self.root, CHAT, question)
        # User edits a LATER step's field (birthday) on About me after secretary_name was posted.
        set_profile_fields(self.root, {"birthday": "05-01"})
        _, result = self.answer(
            "secretary_name",
            {"secretary_name": "Pip", "birthday": "03-14"},
            {"secretary_name": "Pip", "birthday": "born 03-14"},
        )
        self.assertEqual(result["error"], "changed_elsewhere")
        self.assertEqual(profile_fields(self.root)["birthday"], "05-01")

        # Verify() in receipt() runs WITHOUT holding the per-chat flock lock.
        state = setup_flow.load(self.root, CHAT)
        state["done"] = list(setup_flow.STEPS)
        state["phase"] = "steps"
        setup_flow.store(self.root, CHAT, state)
        lock_file = setup_flow.directory(self.root) / (CHAT + ".lock")
        lock_free_during_verify = []

        def fake_verify(*args, **kwargs):
            with open(lock_file, "a+") as fh:
                try:
                    fcntl.flock(fh.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
                    lock_free_during_verify.append(True)
                    fcntl.flock(fh.fileno(), fcntl.LOCK_UN)
                except BlockingIOError:
                    lock_free_during_verify.append(False)
            return {"weather": {"status": "verified"}}

        with patch.object(setup_flow, "verify", side_effect=fake_verify):
            res = setup_flow.receipt(self.root, CHAT, SESSION, "en")
        self.assertEqual(lock_free_during_verify, [True])
        self.assertEqual(res["next"]["action"], "finish")

    def test_forms_are_built_by_code_with_the_secretarys_wording(self):
        self.ready(**READY)
        self.assertEqual(
            self.run_command("ask", {"step": "user_name", "title": "Hi"})[1]["error"],
            "wrong_step",
        )
        self.assertEqual(
            self.run_command("ask", {"step": "secretary_name", "title": ""})[1][
                "error"
            ],
            "invalid_title",
        )
        self.assertEqual(
            self.run_command(
                "ask", {"step": "secretary_name", "title": "Shall I stay Pip?"}
            )[0],
            0,
        )
        form = setup_flow.pending(self.root, CHAT)
        self.assertEqual(
            (form["title"], form["setup"]), ("Shall I stay Pip?", "secretary_name")
        )
        (field,) = form["fields"]
        self.assertEqual(
            [option["value"] for option in field["options"]], ["keep", "keep_all"]
        )
        self.assertEqual(field["options"][0]["label"], "Keep “Pip”")
        self.assertTrue(field["custom"] and field["customFirst"])
        # Choices are saved by code without the secretary.
        self.assertTrue(
            setup_flow.apply_form(
                self.root, CHAT, {"form": form}, {"secretary_name": "keep"}
            )
        )
        self.assertFalse(
            setup_flow.apply_form(
                self.root, CHAT, {"form": form}, {"secretary_name": "keep"}
            ),
            "only the current step",
        )
        question = setup_flow.fallback(self.root, CHAT)
        self.assertEqual(question["title"], "What should I call you?")
        self.assertFalse(
            setup_flow.apply_form(
                self.root, CHAT, {"form": question}, {"user_name": "Sam"}
            ),
            "typed words go to the secretary",
        )
        self.assertEqual(setup_flow.load(self.root, CHAT)["fallbacks"], ["user_name"])

    def test_news_and_holiday_choices_list_bundled_countries_and_regions(self):
        self.ready(**READY)
        state = setup_flow.load(self.root, CHAT)
        state["done"] = list(setup_flow.STEPS[: setup_flow.STEPS.index("news")])
        setup_flow.store(self.root, CHAT, state)
        news = setup_flow.fallback(self.root, CHAT)
        self.assertEqual(
            [option["value"] for option in news["fields"][0]["options"]],
            list(setup_flow.NEWS),
        )
        self.assertEqual(news["fields"][0]["default"], "GB")
        self.assertTrue(
            setup_flow.apply_form(
                self.root,
                CHAT,
                {"form": news},
                {"news_country": "CN", "news_additional_countries": ["CN", "US"]},
            )
        )
        self.assertEqual(
            (
                profile_fields(self.root)["news_country"],
                profile_fields(self.root)["news_additional_countries"],
            ),
            ("CN", "US"),
        )
        holidays = setup_flow.fallback(self.root, CHAT)
        options = [option["value"] for option in holidays["fields"][0]["options"]]
        self.assertEqual((options[0], options[1], options[-1]), ("CN", "US", "none"))
        self.assertEqual(holidays["fields"][0]["default"], ["GB-SCT"])
        with setup_flow.speaking("zh-CN"):
            labels = [
                option["label"]
                for option in setup_flow.fallback(self.root, CHAT)["fields"][0][
                    "options"
                ]
            ]
        self.assertIn("英国 — 苏格兰", labels)

    def test_only_an_initialize_chats_session_runs_setup(self):
        self.assertEqual(self.run_command("next")[1]["error"], "setup_not_active")
        output = io.StringIO()
        with redirect_stdout(output):
            setup_flow.command(self.root, "ses_other", "next", None)
        self.assertEqual(json.loads(output.getvalue())["error"], "setup_not_active")

    def test_concurrent_receipt_during_finalization_does_not_run_verify_twice(self):
        import threading

        self.assertFalse(hasattr(setup_flow, "finalize"))
        self.ready()
        state = setup_flow.load(self.root, CHAT)
        state["done"] = list(setup_flow.STEPS)
        state["phase"] = "steps"
        setup_flow.store(self.root, CHAT, state)

        entered = threading.Event()
        release = threading.Event()
        verify_calls = []
        second_result = []

        def slow_verify(*args, **kwargs):
            verify_calls.append(1)
            entered.set()
            release.wait(timeout=5)
            return {"weather": {"status": "verified"}}

        def racing_caller():
            entered.wait(timeout=5)
            try:
                second_result.append(setup_flow.receipt(self.root, CHAT, SESSION, "en"))
            finally:
                release.set()

        with patch.object(setup_flow, "verify", side_effect=slow_verify):
            worker = threading.Thread(target=racing_caller)
            worker.start()
            first = setup_flow.receipt(self.root, CHAT, SESSION, "en")
            worker.join(timeout=5)

        self.assertEqual(
            len(verify_calls),
            1,
            "verify() must run only once across concurrent receipts",
        )
        self.assertEqual(first["next"]["action"], "finish")
        self.assertEqual(second_result[0]["next"]["action"], "in_progress")
        self.assertTrue(second_result[0]["next"]["busy"])

        # A live slow verify() past 60s (mocked wall clock jump) STILL blocks concurrent receipt(),
        # while releasing the OS lock (as on crash/SIGKILL) lets the next receipt() recover immediately.
        state = setup_flow.load(self.root, CHAT)
        state["phase"] = "steps"
        state["summarized"] = False
        setup_flow.store(self.root, CHAT, state)

        entered2 = threading.Event()
        release2 = threading.Event()
        verify_calls2 = []
        racing_after_jump = []
        fake_now = [1000.0]

        def very_slow_verify(*args, **kwargs):
            verify_calls2.append(1)
            entered2.set()
            release2.wait(timeout=5)
            return {"weather": {"status": "verified"}}

        def racer_after_clock_jump():
            entered2.wait(timeout=5)
            fake_now[0] += 3600.0  # Simulate >60s elapsed while owner is still alive.
            try:
                racing_after_jump.append(
                    setup_flow.receipt(self.root, CHAT, SESSION, "en")
                )
            finally:
                release2.set()

        with (
            patch.object(setup_flow.time, "time", side_effect=lambda: fake_now[0]),
            patch.object(setup_flow, "verify", side_effect=very_slow_verify),
        ):
            t2 = threading.Thread(target=racer_after_clock_jump)
            t2.start()
            res2 = setup_flow.receipt(self.root, CHAT, SESSION, "en")
            t2.join(timeout=5)
        self.assertEqual(len(verify_calls2), 1)
        self.assertEqual(res2["next"]["action"], "finish")
        self.assertEqual(racing_after_jump[0]["next"]["action"], "in_progress")
        self.assertTrue(racing_after_jump[0]["next"]["busy"])

        # After an aborted/crashed run releases the OS lock, the next receipt() recovers immediately.
        state = setup_flow.load(self.root, CHAT)
        state["phase"] = "steps"
        state["summarized"] = False
        setup_flow.store(self.root, CHAT, state)
        with (
            patch.object(setup_flow, "verify", side_effect=RuntimeError("boom")),
            self.assertRaises(RuntimeError),
        ):
            setup_flow.receipt(self.root, CHAT, SESSION, "en")
        with patch.object(
            setup_flow, "verify", return_value={"weather": {"status": "verified"}}
        ) as recover_verify:
            recovered = setup_flow.receipt(self.root, CHAT, SESSION, "en")
        recover_verify.assert_called_once()
        self.assertEqual(recovered["next"]["action"], "finish")


if __name__ == "__main__":
    unittest.main()
