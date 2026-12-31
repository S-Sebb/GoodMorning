"""Secretary avatar choice: validation, server persistence, Account menu picker and routes."""

import tempfile
import unittest
from pathlib import Path

from support import TEMP_ROOT, FakeChamber, selected

from goodmorning.briefings.briefing_document import encode
from goodmorning.paths import WEB_ASSETS
from goodmorning.security.briefing_gateway import GET_ROUTES, POST_ROUTES
from goodmorning.web import language as ui
from goodmorning.web import ui_json
from goodmorning.web.briefing_chat import (
    AVATAR_FILES,
    AVATAR_IDS,
    avatar_id,
    read_avatar,
    write_avatar,
)
from goodmorning.web.briefing_resources import Resources
from goodmorning.web.briefing_server import BrowserApp


class AvatarTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        (self.root / "profile.md").write_text(
            "secretary_language: English\ntimezone: Europe/London\ncity: London, GB\nnews_country: GB\n"
        )

    def test_ids_cover_two_female_and_two_male_scenes(self):
        self.assertEqual(AVATAR_IDS, ("f1", "f2", "m1", "m2"))
        for bad in ("", "F1", "male-1", "../desk-secretary.png", None, 1):
            with self.assertRaises(ValueError):
                avatar_id(bad)

    def test_storage_defaults_and_rejects_symlinks(self):
        self.assertEqual(read_avatar(self.root), "f1")
        self.assertEqual(write_avatar(self.root, "m1"), "m1")
        self.assertEqual(read_avatar(self.root), "m1")
        (self.root / "website-avatar.json").write_text("not json")
        self.assertEqual(read_avatar(self.root), "f1")
        with self.assertRaises(ValueError):
            write_avatar(self.root, "unknown")
        target = self.root / "real.json"
        target.write_text('{"avatar": "f2"}')
        (self.root / "website-avatar.json").unlink()
        (self.root / "website-avatar.json").symlink_to(target)
        with self.assertRaises(ValueError):
            read_avatar(self.root)
        with self.assertRaises(ValueError):
            write_avatar(self.root, "f1")

    def test_auth_pages_omit_legacy_avatar_controls(self):
        source = "<html><head></head><body><main></main></body></html>"
        sign_in = ui.page(source, "csrf")
        self.assertNotIn('id="avatar-settings"', sign_in)
        self.assertNotIn("/avatar.js", sign_in)

    def test_settings_and_bootstrap_follow_saved_avatar(self):
        app = BrowserApp(self.root, FakeChamber())
        settings = app.chat_settings()
        self.assertEqual(settings["avatar"], "f1")
        self.assertEqual([item["id"] for item in settings["avatars"]], list(AVATAR_IDS))
        self.assertTrue(
            all(
                item[variant].startswith("/assets/")
                for item in settings["avatars"]
                for variant in ("day", "night", "profile")
            )
        )
        self.assertEqual(
            ui_json.bootstrap_json(app, "chat")["secretary"]["avatar"], "f1"
        )
        self.assertEqual(app.set_avatar("f2"), "f2")
        self.assertEqual(app.chat_settings()["avatar"], "f2")
        self.assertEqual(
            ui_json.bootstrap_json(app, "chat")["secretary"]["avatar"], "f2"
        )
        with self.assertRaises(ValueError):
            app.set_avatar("unknown")

    def test_resources_and_gateway_serve_every_scene_and_profile(self):
        resources = Resources(WEB_ASSETS)
        filenames = [name for files in AVATAR_FILES.values() for name in files.values()]
        self.assertEqual(len(set(filenames)), 20)
        for filename in filenames:
            self.assertIn(filename, resources.urls)
            self.assertTrue(GET_ROUTES.fullmatch("/" + filename), filename)
        self.assertTrue(GET_ROUTES.fullmatch("/api/avatar"))
        self.assertTrue(POST_ROUTES.fullmatch("/api/avatar"))
        for variant in ("day", "night", "profile"):
            self.assertTrue(POST_ROUTES.fullmatch("/api/avatar/upload/" + variant))
        self.assertFalse(POST_ROUTES.fullmatch("/api/avatar/upload"))
        hashed = "/assets/" + "a" * 64 + "/desk-secretary-m1.png"
        self.assertTrue(GET_ROUTES.fullmatch(hashed))
        self.assertFalse(GET_ROUTES.fullmatch("/desk-secretary-evil.png"))
        self.assertFalse(GET_ROUTES.fullmatch("/desk-secretary-profile-animated.png"))

    def test_built_in_portraits_animate_only_without_reduced_motion(self):
        from PIL import Image

        for files in AVATAR_FILES.values():
            for still, moving in (("day", "dayAnimated"), ("night", "nightAnimated")):
                with (
                    Image.open(WEB_ASSETS / files[still]) as base,
                    Image.open(WEB_ASSETS / files[moving]) as image,
                ):
                    self.assertTrue(image.is_animated, files[moving])
                    self.assertEqual(image.size, base.size)
                    self.assertEqual(
                        image.convert("RGBA").getextrema()[3][0],
                        0,
                        "Background stays transparent",
                    )

    def test_avatar_is_private_per_runtime_and_survives_viewer_restart(self):
        profiles = {}
        apps = {}
        for name in ("alice", "bob"):
            runtime = self.root / name
            runtime.mkdir(mode=0o700)
            profile = runtime / "profile.md"
            profile.write_bytes((self.root / "profile.md").read_bytes())
            profiles[name] = profile.read_bytes()
            apps[name] = BrowserApp(runtime, FakeChamber())
        apps["alice"].set_avatar("f2")
        apps["bob"].set_avatar("m2")
        for name, selected in (("alice", "f2"), ("bob", "m2")):
            runtime = self.root / name
            self.assertEqual(
                (runtime / "website-avatar.json").stat().st_mode & 0o777, 0o600
            )
            restarted = BrowserApp(runtime, FakeChamber())
            self.assertEqual(restarted.avatar(), selected)
            self.assertEqual(restarted.chat_settings()["avatar"], selected)
            for page_name in ("chat", "gm", "gn"):
                self.assertEqual(
                    ui_json.bootstrap_json(restarted, page_name)["secretary"]["avatar"],
                    selected,
                )
            self.assertEqual((runtime / "profile.md").read_bytes(), profiles[name])
        apps["alice"].set_avatar("m1")
        self.assertEqual(BrowserApp(self.root / "alice", FakeChamber()).avatar(), "m1")
        self.assertEqual(apps["bob"].avatar(), "m2")

    def test_briefings_keep_saved_content_across_avatar_switches(self):
        app = BrowserApp(self.root, FakeChamber())
        day = app.today()
        (self.root / "daily").mkdir()
        document = encode(
            {
                "v": 1,
                "greeting": "Hello.",
                "opening": "A saved greeting.",
                "sections": [["notes", [["p", "Keep this saved content."]]]],
            }
        )
        for kind in ("gm", "gn"):
            source = self.root / "daily" / f"{day}.{kind}.json"
            source.write_text(document)
            for selected in AVATAR_IDS:
                app.set_avatar(selected)
                boot = ui_json.bootstrap_json(app, kind)
                self.assertEqual(boot["secretary"]["avatar"], selected)
                entry = next(
                    a for a in boot["secretary"]["avatars"] if a["id"] == selected
                )
                self.assertEqual(
                    entry["night" if kind == "gn" else "day"],
                    app.avatar_sources()[selected]["night" if kind == "gn" else "day"],
                )
                edition = ui_json.edition_json(app, day, kind)
                self.assertEqual(
                    edition["sections"][0]["blocks"][0]["text"],
                    "Keep this saved content.",
                )
                self.assertEqual(source.read_text(), document)
        self.assertEqual(app.chamber.calls, [])

    def test_avatar_strings_translate(self):
        for key in (
            "Secretary avatar",
            "Secretary avatars",
            "Upload your own avatar",
            "Avatar {number}",
            "Saving avatar…",
            "Avatar could not be saved. Try again.",
        ):
            self.assertTrue(ui.CATALOG.get(key, "").strip(), key)
        with selected(ui.CURRENT, "zh-CN"):
            self.assertNotEqual(ui.text("Secretary avatar"), "Secretary avatar")


if __name__ == "__main__":
    unittest.main()
