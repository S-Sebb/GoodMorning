"""The secretary changes website settings only through scoped, turn-bound, one-time requests."""

import contextlib
import hashlib
import io
import json
import os
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from support import TEMP_ROOT

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.runtime_files import profile_fields
from goodmorning.web import website_settings
from goodmorning.web.briefing_chat import read_avatar
from goodmorning.web.chat_actions import action_history, read_changes

SESSION = "ses_settings"
CHAT = "c" * 32
PAGE = "a" * 32  # The sending page's token; the turn keeps only its hash.
MARK = hashlib.sha256(PAGE.encode()).hexdigest()


def chats(root, turns, session=SESSION, chat=CHAT):
    (root / "browser-chats").mkdir(exist_ok=True)
    path = root / "browser-chats" / "chats.json"
    items = json.loads(path.read_text()) if path.exists() else {}
    items[chat] = {
        "id": chat,
        "mode": "secretary",
        "session": session,
        "state": "running",
        "turns": turns,
    }
    path.write_text(json.dumps(items))


def turn(identifier, **extra):
    return {"id": identifier, "text": "Hi", "accepted": 1.0, "page": MARK} | extra


class WebsiteSettingsTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        chats(self.root, [turn("t1"), turn("t2")])
        self.keys = 0

    def helper(self, request, session=SESSION, key=None):
        self.keys += 1
        args = [
            "--secretary-dir",
            str(self.root),
            "--session",
            session,
            "--request-key",
            key or f"key-{self.keys}",
            "--input-json",
            json.dumps(request),
        ]
        with (
            contextlib.redirect_stdout(io.StringIO()) as out,
            patch.dict(os.environ, {}, clear=False),
        ):
            os.environ.pop("OPENCODE_SESSION_ID", None)
            code = website_settings.main(args)
        return code, json.loads(out.getvalue())

    def requests(self):
        return website_settings.load(self.root)["requests"]

    def claim(self, seq, setting="style", page=PAGE, tap=False, finished=True):
        return website_settings.claim(
            self.root,
            CHAT,
            seq,
            {"setting": setting, "page": page, "tap": tap},
            finished,
        )

    def test_avatar_saves_at_once_and_page_settings_wait_for_the_page(self):
        code, receipt = self.helper({"setting": "avatar", "value": "m2"})
        self.assertEqual((code, receipt["applies"]), (0, "account"))
        self.assertEqual(read_avatar(self.root), "m2")
        code, receipt = self.helper({"setting": "night_scheme", "value": "city-lights"})
        self.assertEqual((code, receipt["applies"]), (0, "this_page"))
        self.assertIn("do not claim it already changed", receipt["next"])

    def test_requests_belong_to_the_newest_turn_the_engine_accepted(self):
        self.helper({"setting": "style", "value": "pixel"})
        self.assertEqual(self.requests()[0]["turn"], "t2")
        # Unsure which message asked, the helper refuses instead of guessing: a newest message not
        # yet acknowledged by the engine (a fast helper, or another tab's), or one that interrupted.
        for newest in (
            {"id": "t3", "text": "Hi", "prompt_hash": "c", "page": MARK},
            turn("t3", interrupt=True),
        ):
            chats(self.root, [turn("t1"), turn("t2"), newest])
            for request in (
                {"setting": "night_scheme", "value": "starry"},
                {"setting": "avatar", "value": "f2"},
            ):
                code, receipt = self.helper(request)
                self.assertEqual((code, receipt["error"]), (1, "ask_again"), newest)
        self.assertEqual(len(self.requests()), 1)
        self.assertEqual(read_avatar(self.root), "f1")
        chats(self.root, [turn("t1"), turn("t2", undelivered=True)])
        self.helper({"setting": "style", "value": "soft"})
        self.assertEqual(self.requests()[1]["turn"], "t1")
        code, receipt = self.helper(
            {"setting": "style", "value": "pixel"}, session="ses_unknown"
        )
        self.assertEqual((code, receipt["error"]), (1, "no_active_turn"))

    def test_the_engines_session_wins_over_the_models_argument(self):
        chats(self.root, [turn("o1")], session="ses_other", chat="d" * 32)
        args = [
            "--secretary-dir",
            str(self.root),
            "--session",
            "ses_other",
            "--request-key",
            "k",
            "--input-json",
            '{"setting":"style","value":"pixel"}',
        ]
        with (
            contextlib.redirect_stdout(io.StringIO()),
            patch.dict(os.environ, {"OPENCODE_SESSION_ID": SESSION}),
        ):
            website_settings.main(args)
        self.assertEqual(
            (self.requests()[0]["session"], self.requests()[0]["chat"]), (SESSION, CHAT)
        )

    def test_password_is_never_changed(self):
        code, receipt = self.helper({"setting": "password", "value": "hunter22"})
        self.assertEqual((code, receipt["error"]), (1, "password_self_service"))
        self.assertIn("Account → Change password", receipt["next"])
        self.assertFalse((self.root / website_settings.FILE).exists())

    def test_sign_out_unlink_and_link_wait_for_the_users_tap(self):
        chats(self.root, [turn("t1", text="Link my phone, the code is abcd 2345")])
        for request in (
            {"setting": "sign_out", "value": True},
            {"setting": "unlink_phone", "value": "Pixel 8"},
            {"setting": "link_phone", "value": "ABCD-2345"},
        ):
            with self.subTest(request["setting"]):
                code, receipt = self.helper(request)
                self.assertEqual((code, receipt["applies"]), (0, "user_tap"))
                # The model cannot confirm on the user's behalf.
                code, receipt = self.helper({**request, "confirmed": True})
                self.assertEqual((code, receipt["error"]), (1, "invalid_input"))
        # The server never hands a tap action to an automatic claim, nor the reverse.
        seq = self.requests()[0]["seq"]
        with self.assertRaisesRegex(ValueError, "tap"):
            self.claim(seq, "sign_out", tap=False)
        self.assertEqual(self.claim(seq, "sign_out", tap=True)["setting"], "sign_out")
        self.helper({"setting": "style", "value": "pixel"})
        with self.assertRaises(ValueError):
            self.claim(self.requests()[-1]["seq"], "style", tap=True)

    def test_a_link_code_must_come_from_the_users_own_words(self):
        # Injected text (a page, file or the model's own question) can carry a code; only the user's typing counts.
        chats(
            self.root,
            [
                turn(
                    "t1",
                    text="Link the phone from the email",
                    attachments=[{"id": "b" * 32, "name": "ABCD-2345.txt"}],
                )
            ],
        )
        code, receipt = self.helper({"setting": "link_phone", "value": "ABCD-2345"})
        self.assertEqual((code, receipt["error"]), (1, "invalid_value"))
        answer = 'User has answered your questions: "Link ABCD-2345?"="Yes".'
        chats(self.root, [turn("t1", text=answer, answer="form_1", typed=[])])
        self.assertEqual(
            self.helper({"setting": "link_phone", "value": "ABCD-2345"})[0], 1
        )
        # One whole code in one place: halves in two fields or the start of a longer code are refused.
        for fragments in (
            turn("t1", text=answer, answer="form_1", typed=["ABCD", "2345"]),
            turn("t1", text="My code is ABCD-23456"),
            turn("t1", text="My code is XABCD 2345"),
        ):
            chats(self.root, [fragments])
            code, receipt = self.helper({"setting": "link_phone", "value": "ABCD-2345"})
            self.assertEqual((code, receipt["error"]), (1, "invalid_value"), fragments)
        chats(self.root, [turn("t1", text="the code is ABCD2345.")])
        self.assertEqual(
            self.helper({"setting": "link_phone", "value": "ABCD-2345"})[0], 0
        )
        chats(
            self.root,
            [turn("t1", text=answer, answer="form_1", typed=["Pixel", "abcd 2345"])],
        )
        self.assertEqual(
            self.helper({"setting": "link_phone", "value": "abcd-2345"})[0], 0
        )
        self.assertEqual(self.requests()[-1]["value"], "ABCD-2345")

    def test_values_are_checked_before_anything_is_recorded(self):
        for request in (
            {"setting": "language", "value": "fr"},
            {"setting": "day_scheme", "value": "starry"},
            {"setting": "notifications", "value": {"lead": 7}},
            {"setting": "notifications", "value": {"gm_time": "7am"}},
            {"setting": "notifications_here", "value": "on"},
            {"setting": "link_phone", "value": "ABC"},
            {"setting": "sign_out", "value": "yes"},
            {"setting": "username", "value": "pip"},
        ):
            with self.subTest(request):
                code, receipt = self.helper(request)
                self.assertEqual(code, 1, receipt)
        self.assertFalse((self.root / website_settings.FILE).exists())

    def test_widget_messages_record_only_tap_settings_and_save_the_avatar(self):
        def listed(*names):
            return [{"name": name, "ref": f"{i:024x}"} for i, name in enumerate(names)]

        targets = {
            "devices": listed("Work laptop", "Home PC"),
            "phones": listed("Pixel 8", "Pixel 8"),
        }
        chats(self.root, [turn("w1", source="widget", targets=targets)])
        # Only a name the message's own list holds exactly once.
        for request, pop_up in (
            (
                {"setting": "device_notifications_off", "value": "Kitchen tablet"},
                "Notifications → Devices with notifications",
            ),
            (
                {"setting": "device_notifications_off", "value": "laptop"},
                "Notifications → Devices with notifications",
            ),
            ({"setting": "unlink_phone", "value": "Pixel 8"}, "Phones → Linked phones"),
        ):
            code, receipt = self.helper(request)
            self.assertEqual((code, receipt["error"]), (1, "invalid_value"), receipt)
            self.assertIn(f"choose it in {pop_up}", receipt["next"])
        targets["phones"] = listed("Pixel 8", "Pixel 6")
        chats(self.root, [turn("w1", source="widget", targets=targets)])
        code, receipt = self.helper({"setting": "night_scheme", "value": "starry"})
        self.assertEqual((code, receipt["error"]), (1, "widget_source"))
        code, receipt = self.helper({"setting": "avatar", "value": "f2"})
        self.assertEqual((code, receipt["applies"]), (0, "account"))
        for request in (
            {"setting": "language", "value": "zh-CN"},
            {"setting": "device_notifications_off", "value": "work  LAPTOP"},
            {"setting": "unlink_phone", "value": "Pixel 8"},
        ):
            code, receipt = self.helper(request)
            self.assertEqual((code, receipt["applies"]), (0, "user_tap"), receipt)
        # As listed, with the gateway's reference to that one device.
        self.assertEqual(
            (self.requests()[2]["value"], self.requests()[2]["target"]),
            ("Work laptop", f"{0:024x}"),
        )
        # Only a tap claims them, always with the request's one operation and deadline, and one is
        # done only once the gateway reports that operation's write.
        with self.assertRaisesRegex(ValueError, "only by a tap"):
            self.claim(2, "language")
        claimed = self.claim(2, "language", tap=True)
        self.assertEqual(
            claimed["deadline"],
            self.requests()[1]["created"] + website_settings.CLAIM_SECONDS,
        )
        self.assertEqual(self.claim(2, "language", tap=True), claimed)
        self.assertEqual(website_settings.state(self.requests()[1]), "applying")
        report = {
            "setting": "language",
            "page": PAGE,
            "ok": True,
            "operation": claimed["operation"],
        }
        for wrong in ({"page": "b" * 32}, {"operation": "other"}, {"operation": None}):
            with self.assertRaisesRegex(ValueError, "Unknown"):
                website_settings.applied(self.root, CHAT, 2, report | wrong)
        website_settings.applied(self.root, CHAT, 2, report)
        self.assertEqual(website_settings.state(self.requests()[1]), "used")
        self.assertEqual(
            self.claim(2, "language", tap=True), {"claimed": False, "state": "used"}
        )

    def test_an_interrupt_after_the_turn_was_read_still_voids_the_request(self):
        chats(self.root, [turn("t1")])
        read = website_settings.dispatched_turn

        def interrupted(runtime, session):
            # The interrupting message arrives between the helper's read and its record.
            found = read(runtime, session)
            website_settings.invalidate(runtime, CHAT, ["t1"])
            return found

        with patch.object(website_settings, "dispatched_turn", interrupted):
            code, receipt = self.helper({"setting": "style", "value": "pixel"})
        self.assertEqual((code, receipt["error"]), (1, "ask_again"))
        self.assertEqual(self.requests(), [])

    def test_interrupt_markers_last_as_long_as_requests_do(self):
        old = time.time() - website_settings.KEEP_SECONDS - 60
        with patch("goodmorning.web.website_settings.time.time", return_value=old):
            website_settings.invalidate(self.root, "b" * 32, ["t0"])
        website_settings.invalidate(self.root, "d" * 32, ["t2"])
        # An interrupt elsewhere keeps a fresh marker on a conversation that has no request yet.
        website_settings.invalidate(self.root, CHAT, ["t1"])
        data = website_settings.load(self.root)
        self.assertEqual(sorted(data["void"]), sorted(["d" * 32, CHAT]))
        self.assertEqual(website_settings.voided(data, "d" * 32), ["t2"])

    def test_a_retry_records_once_and_a_reused_key_changes_nothing(self):
        self.helper({"setting": "avatar", "value": "m1"}, key="same")
        _, receipt = self.helper({"setting": "avatar", "value": "m1"}, key="same")
        self.assertTrue(receipt["repeated"])
        code, receipt = self.helper({"setting": "avatar", "value": "f2"}, key="same")
        self.assertEqual((code, receipt["error"]), (1, "request_key_reused"))
        self.assertEqual(read_avatar(self.root), "m1")
        self.assertEqual(len(self.requests()), 1)

    def test_dedup_records_outlive_a_long_conversation(self):
        for index in range(120):
            self.helper({"setting": "open", "value": "appearance"}, key=f"k{index}")
        _, receipt = self.helper({"setting": "open", "value": "appearance"}, key="k0")
        self.assertTrue(receipt["repeated"])

    def test_request_ids_are_never_reused_after_old_ones_are_pruned(self):
        self.helper({"setting": "sign_out", "value": True})
        later = time.time() + website_settings.KEEP_SECONDS + 60
        with patch("goodmorning.web.website_settings.time.time", return_value=later):
            self.helper({"setting": "style", "value": "pixel"})
        self.assertEqual([entry["seq"] for entry in self.requests()], [2])
        # An old card for request 1 (a sign-out) meets nothing, and a card names its exact setting.
        with self.assertRaises(ValueError):
            self.claim(1, "sign_out", tap=True)
        with self.assertRaises(ValueError):
            self.claim(2, "sign_out", tap=True)

    def test_avatar_uploads_come_only_from_the_answered_message(self):
        files = self.root / "browser-uploads" / ("a" * 32) / "files"
        files.mkdir(parents=True)
        (files / "me.png").write_bytes(b"not an image")
        other = self.root / "elsewhere.png"
        other.write_bytes(b"x")
        code, receipt = self.helper(
            {
                "setting": "avatar_upload",
                "value": {"variant": "day", "source": str(other)},
            }
        )
        self.assertEqual((code, receipt["error"]), (1, "invalid_value"))
        chats(self.root, [turn("t1", attachments=[{"id": "a" * 32, "name": "me.png"}])])
        code, receipt = self.helper(
            {
                "setting": "avatar_upload",
                "value": {"variant": "day", "source": str(files / "me.png")},
            }
        )
        self.assertEqual(
            code, 1
        )  # Reached the image check: the attachment itself was accepted.
        self.assertIn("PNG, JPEG or WebP", receipt["next"])
        self.assertEqual(read_avatar(self.root), "f1")

    def test_only_the_sending_page_claims_once_after_the_reply_and_never_a_stale_one(
        self,
    ):
        self.helper({"setting": "style", "value": "pixel"})
        self.helper({"setting": "style", "value": "soft"})
        with self.assertRaises(ValueError):
            website_settings.claim(
                self.root,
                "d" * 32,
                1,
                {"setting": "style", "page": PAGE, "tap": False},
                True,
            )
        # Another tab, a reloaded page or a duplicated one has another token.
        with self.assertRaisesRegex(ValueError, "Only the page"):
            self.claim(1, page="b" * 32)
        self.assertEqual(
            self.claim(1, finished=False), {"claimed": False, "state": "running"}
        )
        self.assertEqual(
            self.claim(1),
            {"claimed": True, "seq": 1, "setting": "style", "value": "pixel"},
        )
        self.assertEqual(self.claim(1), {"claimed": False, "state": "used"})
        with patch(
            "goodmorning.web.website_settings.time.time",
            return_value=time.time() + 11 * 60,
        ):
            self.assertEqual(self.claim(2), {"claimed": False, "state": "stale"})

    def test_a_request_from_a_widget_turn_has_no_page_to_claim_it(self):
        chats(self.root, [turn("t1", page=None)])
        self.helper({"setting": "style", "value": "pixel"})
        with self.assertRaisesRegex(ValueError, "Only the page"):
            self.claim(1)

    def test_history_shows_only_this_conversation_under_its_own_turn(self):
        self.helper({"setting": "style", "value": "pixel"})
        chats(self.root, [turn("o1")], session="ses_other", chat="d" * 32)
        self.helper({"setting": "style", "value": "soft"}, session="ses_other")
        changes, unavailable = read_changes(self.root, SESSION)
        self.assertFalse(unavailable)
        self.assertEqual([entry["action"]["value"] for entry in changes], ["pixel"])
        self.assertEqual(
            (changes[0]["from_turn"], changes[0]["action"]["state"]), ("t2", "open")
        )
        # Placed by its turn, not its time: it was recorded after t3 started.
        messages = [
            {"id": "u1", "role": "user", "_turn": "t1"},
            {"id": "u2", "role": "user", "_turn": "t2"},
            {"id": "u3", "role": "user", "_turn": "t3"},
        ]
        turns = [
            {"id": "t1", "created": 1.0},
            {"id": "t2", "created": 2.0},
            {"id": "t3", "created": 3.0},
        ]
        placed = action_history(messages, changes, turns, 1.0)
        self.assertEqual(
            [entry["id"] for entry in placed], ["u1", "u2", changes[0]["id"], "u3"]
        )

    def test_location_saves_immediately_across_web_and_widget_with_idempotency(self):
        fake_places = {
            "Tokyo": [
                {
                    "name": "Tokyo",
                    "admin1": "Tokyo",
                    "country": "Japan",
                    "country_code": "JP",
                    "timezone": "Asia/Tokyo",
                    "latitude": 35.6895,
                    "longitude": 139.6917,
                    "population": 9733276,
                }
            ],
            "Shanghai": [
                {
                    "name": "Shanghai",
                    "admin1": "Shanghai Municipality",
                    "country": "China",
                    "country_code": "CN",
                    "timezone": "Asia/Shanghai",
                    "latitude": 31.2222,
                    "longitude": 121.4581,
                    "population": 24874500,
                }
            ],
            "Cambridge": [
                {
                    "name": "Cambridge",
                    "admin1": "England",
                    "country": "United Kingdom",
                    "country_code": "GB",
                    "timezone": "Europe/London",
                    "latitude": 52.2,
                    "longitude": 0.1167,
                    "population": 145674,
                },
                {
                    "name": "Cambridge",
                    "admin1": "Massachusetts",
                    "country": "United States",
                    "country_code": "US",
                    "timezone": "America/New_York",
                    "latitude": 42.3751,
                    "longitude": -71.1056,
                    "population": 110402,
                },
            ],
        }

        def fake_fetch(url, timeout=8):
            from urllib.parse import parse_qs, urlparse

            name = parse_qs(urlparse(url).query).get("name", [""])[0]
            return {"results": fake_places.get(name, [])}

        with patch("goodmorning.weather.http_get_json", side_effect=fake_fetch):
            # Without profile.md, location change refuses cleanly.
            code, receipt = self.helper({"setting": "location", "value": "Tokyo, JP"})
            self.assertEqual((code, receipt["error"]), (1, "profile_uninitialized"))

            (self.root / "profile.md").write_text(
                'city: "London, England, GB"\nregion: "global"\ntimezone: "Europe/London"\nnews_country: "GB"\n'
            )
            # Empty, non-string, unknown, and ambiguous values are rejected before writing.
            for bad in ("", "   ", 42):
                code, receipt = self.helper({"setting": "location", "value": bad})
                self.assertEqual((code, receipt["error"]), (1, "invalid_value"), bad)
            code, missing = self.helper({"setting": "location", "value": "Atlantis"})
            self.assertEqual((code, missing["error"]), (1, "location_not_found"))
            code, ambig = self.helper({"setting": "location", "value": "Cambridge"})
            self.assertEqual((code, ambig["error"]), (1, "ambiguous_location"))
            self.assertEqual(profile_fields(self.root)["city"], "London, England, GB")
            self.assertEqual(profile_fields(self.root)["timezone"], "Europe/London")

            # Valid location saves city, region, and timezone atomically with applies: "account".
            code, receipt = self.helper(
                {"setting": "location", "value": "Tokyo, JP"}, key="loc-1"
            )
            self.assertEqual(
                (code, receipt["applies"], receipt["value"]),
                (
                    0,
                    "account",
                    {"city": "Tokyo, JP", "region": "global", "timezone": "Asia/Tokyo"},
                ),
            )
            saved = profile_fields(self.root)
            self.assertEqual(
                (
                    saved["city"],
                    saved["region"],
                    saved["timezone"],
                    saved["news_country"],
                ),
                ("Tokyo, JP", "global", "Asia/Tokyo", "GB"),
            )

            # Repeated request-key is idempotent; reusing key for another place is refused.
            code, again = self.helper(
                {"setting": "location", "value": "Tokyo, JP"}, key="loc-1"
            )
            self.assertEqual(
                (code, again["repeated"], again["id"]), (0, True, receipt["id"])
            )
            code, conflict = self.helper(
                {"setting": "location", "value": "Shanghai, CN"}, key="loc-1"
            )
            self.assertEqual((code, conflict["error"]), (1, "request_key_reused"))
            self.assertEqual(profile_fields(self.root)["timezone"], "Asia/Tokyo")

            # Already-saved account setting cannot be claimed by a page.
            with self.assertRaisesRegex(ValueError, "Unknown settings request"):
                self.claim(receipt["id"], setting="location")

            # Action history emits a saved receipt card.
            changes, unavailable = read_changes(self.root, SESSION)
            self.assertFalse(unavailable)
            self.assertEqual(
                (
                    changes[-1]["action"]["setting"],
                    changes[-1]["action"]["value"],
                    changes[-1]["action"]["state"],
                ),
                (
                    "location",
                    {"city": "Tokyo, JP", "region": "global", "timezone": "Asia/Tokyo"},
                    "saved",
                ),
            )

            # Android chat widget saves location immediately too (including mainland-china region).
            chats(self.root, [turn("w1", source="widget", page=None)])
            code, widget_receipt = self.helper(
                {"setting": "location", "value": "Shanghai, CN"}, key="loc-widget"
            )
            self.assertEqual((code, widget_receipt["applies"]), (0, "account"))
            saved = profile_fields(self.root)
            self.assertEqual(
                (saved["city"], saved["region"], saved["timezone"]),
                (
                    "Shanghai, Shanghai Municipality, CN",
                    "mainland-china",
                    "Asia/Shanghai",
                ),
            )

            # open: location is valid on web, refused on widget.
            code, open_widget = self.helper({"setting": "open", "value": "location"})
            self.assertEqual((code, open_widget["error"]), (1, "widget_source"))
            chats(self.root, [turn("t1")])
            code, open_web = self.helper({"setting": "open", "value": "location"})
            self.assertEqual(
                (code, open_web["applies"], open_web["value"]),
                (0, "this_page", "location"),
            )

            # Legacy historical "timezone" entries remain readable as saved.
            self.assertEqual(
                website_settings.state({"setting": "timezone", "created": 1.0}), "saved"
            )


if __name__ == "__main__":
    unittest.main()
