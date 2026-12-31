"""Custom portrait validation, persistence and authenticated gateway round trips."""

import io
import json
import secrets
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import patch
from urllib.error import HTTPError
from urllib.request import Request

import test_chat_uploads
from PIL import Image
from support import TEMP_ROOT, FakeChamber, QuickServer, session_cookie

from goodmorning.briefings.briefing_document import encode
from goodmorning.web.avatar_images import MAX_AVATAR_BYTES, find_image, read_image
from goodmorning.web.briefing_server import BrowserApp, serve_live


def portrait(color="red", format="PNG", size=(90, 120)):
    output = io.BytesIO()
    Image.new("RGB", size, color).save(output, format=format)
    return output.getvalue()


class CustomAvatarTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        (self.root / "profile.md").write_text(
            "timezone: Europe/London\nsecretary_language: English\n"
        )
        self.app = BrowserApp(self.root, FakeChamber())

    def test_supported_formats_are_normalized_and_keep_all_defaults(self):
        for format in ("PNG", "JPEG", "WEBP"):
            settings = self.app.upload_avatar(portrait(format=format, size=(1030, 700)))
            self.assertEqual(settings["avatar"], "custom")
            self.assertEqual(
                [item["id"] for item in settings["avatars"]],
                ["f1", "f2", "m1", "m2", "custom"],
            )
            with Image.open(io.BytesIO(read_image(self.root)[1])) as image:
                self.assertEqual(image.format, "PNG")
                self.assertEqual(image.size, (1024, 696))
                self.assertEqual(image.info, {})
        for filename in ("website-avatar.json", "website-avatar-image.json"):
            self.assertEqual((self.root / filename).stat().st_mode & 0o777, 0o600)

    def test_restart_default_switch_and_account_isolation(self):
        self.app.upload_avatar(portrait())
        restarted = BrowserApp(self.root, FakeChamber())
        self.assertEqual(restarted.avatar(), "custom")
        self.assertEqual(restarted.chat_settings()["avatar"], "custom")
        other = self.root / "other"
        other.mkdir()
        self.assertNotIn("custom", BrowserApp(other, FakeChamber()).avatar_sources())
        self.app.set_avatar("m2")
        self.assertIn("custom", self.app.avatar_sources())
        self.app.set_avatar("custom")
        self.assertEqual(self.app.avatar(), "custom")
        with self.assertRaises(ValueError):
            BrowserApp(other, FakeChamber()).set_avatar("custom")

    def test_photo_orientation_is_applied_and_private_metadata_is_removed(self):
        image = Image.new("RGB", (60, 90), "blue")
        exif = Image.Exif()
        exif[274] = 6
        exif[315] = "Private photographer"
        output = io.BytesIO()
        image.save(output, format="PNG", exif=exif, icc_profile=b"private profile")
        self.app.upload_avatar(output.getvalue())
        with Image.open(io.BytesIO(read_image(self.root)[1])) as normalized:
            self.assertEqual(normalized.size, (90, 60))
            self.assertEqual(normalized.info, {})

    def test_replacement_refreshes_saved_briefings_without_editing_them(self):
        day = self.app.today()
        daily = self.root / "daily"
        daily.mkdir()
        document = encode(
            {
                "v": 1,
                "greeting": "Hello.",
                "opening": "Your saved briefing.",
                "sections": [["notes", [["p", "Keep this."]]]],
            }
        )
        for kind in ("gm", "gn"):
            (daily / f"{day}.{kind}.json").write_text(document)
        from goodmorning.web import ui_json

        first = self.app.upload_avatar(portrait())["avatars"][-1]["night"]
        for kind in ("gm", "gn"):
            boot = ui_json.bootstrap_json(self.app, kind)
            self.assertEqual(boot["secretary"]["avatar"], "custom")
            custom_entry = next(
                a for a in boot["secretary"]["avatars"] if a["id"] == "custom"
            )
            self.assertEqual(custom_entry["night"], first)
        second = self.app.upload_avatar(portrait("blue"))["avatars"][-1]["night"]
        self.assertNotEqual(first, second)
        for kind in ("gm", "gn"):
            boot = ui_json.bootstrap_json(self.app, kind)
            custom_entry = next(
                a for a in boot["secretary"]["avatars"] if a["id"] == "custom"
            )
            self.assertEqual(custom_entry["night"], second)
            self.assertEqual((daily / f"{day}.{kind}.json").read_text(), document)
        self.assertEqual(self.app.chamber.calls, [])

    def test_invalid_uploads_preserve_previous_portrait(self):
        self.app.upload_avatar(portrait())
        previous = read_image(self.root)
        for data in (
            b"",
            b'<svg onload="alert(1)"/>',
            b"not an image",
            portrait()[:30],
            b"x" * (MAX_AVATAR_BYTES + 1),
            portrait(size=(5000, 4000)),
        ):
            with self.assertRaises(ValueError):
                self.app.upload_avatar(data)
            self.assertEqual(read_image(self.root), previous)
            self.assertEqual(self.app.avatar(), "custom")

    def test_day_night_and_profile_uploads_fall_back_and_replace_only_their_own_image(
        self,
    ):
        day = self.app.upload_avatar(portrait("yellow"), "day")["avatars"][-1]
        self.assertEqual((day["night"], day["profile"]), (day["day"], None))
        self.assertIsNone(self.app.avatar_sources()["custom"]["profile"])
        night = self.app.upload_avatar(portrait("navy"), "night")["avatars"][-1]
        self.assertEqual(night["day"], day["day"])
        self.assertNotEqual(night["night"], day["day"])
        settings = self.app.upload_avatar(portrait("green", size=(300, 200)), "profile")
        custom = settings["avatars"][-1]
        self.assertEqual(
            (custom["day"], custom["night"], settings["avatar"]),
            (day["day"], night["night"], "custom"),
        )
        with Image.open(io.BytesIO(read_image(self.root, "profile")[1])) as image:
            self.assertEqual(image.size, (512, 512))
        from goodmorning.web import ui_json

        for kind, variant in (("gm", "day"), ("gn", "night")):
            boot = ui_json.bootstrap_json(self.app, kind)
            custom_entry = next(
                a for a in boot["secretary"]["avatars"] if a["id"] == "custom"
            )
            self.assertEqual(custom_entry[variant], custom[variant])
            self.assertEqual(custom_entry["profile"], custom["profile"])
        for url in (custom["day"], custom["night"], custom["profile"]):
            self.assertTrue(find_image(self.root, url.rsplit("/", 1)[1][:-4]))
        with self.assertRaises(KeyError):
            self.app.upload_avatar(portrait(), "evening")

    def test_profile_alone_stands_in_for_both_scenes(self):
        custom = self.app.upload_avatar(portrait(), "profile")["avatars"][-1]
        self.assertEqual(custom["day"], custom["profile"])
        self.assertEqual(custom["night"], custom["profile"])

    def test_opaque_avatars_stay_rgb_transparent_stay_rgba_and_digest_cache_hits(self):
        from goodmorning.web import avatar_images

        # Opaque image is stored as RGB (not unnecessarily promoted to RGBA).
        self.app.upload_avatar(portrait("red", format="JPEG"), "night")
        with Image.open(io.BytesIO(read_image(self.root, "night")[1])) as stored:
            self.assertEqual(stored.mode, "RGB")

        # Image with actual transparency keeps RGBA.
        alpha_img = Image.new("RGBA", (64, 64), (10, 20, 30, 128))
        buf = io.BytesIO()
        alpha_img.save(buf, format="PNG")
        self.app.upload_avatar(buf.getvalue(), "day")
        with Image.open(io.BytesIO(read_image(self.root, "day")[1])) as stored_alpha:
            self.assertEqual(stored_alpha.mode, "RGBA")

        # Repeated image_urls() hits the in-memory digest cache without re-reading JSON.
        first = avatar_images.image_urls(self.root)
        with patch.object(
            avatar_images,
            "read_image",
            side_effect=AssertionError("should use digest cache"),
        ):
            second = avatar_images.image_urls(self.root)
        self.assertEqual(second, first)

    def test_symlink_storage_is_never_followed(self):
        target = self.root / "untouched"
        target.write_text("unchanged")
        for name in (
            "website-avatar-image.json",
            "website-avatar-image-day.json",
            "website-avatar-image-profile.json",
            "website-avatar.json",
        ):
            path = self.root / name
            path.symlink_to(target)
            for variant in ("day", "night", "profile"):
                with self.assertRaises(ValueError):
                    self.app.upload_avatar(portrait(), variant)
            self.assertEqual(target.read_text(), "unchanged")
            path.unlink()


class CustomAvatarHTTPTests(unittest.TestCase):
    def setUp(self):
        self.backend_fixture = test_chat_uploads.UploadHTTPTests()
        self.backend_fixture.setUp()
        self.addCleanup(self.backend_fixture.doCleanups)
        self.fixture = self.backend_fixture.fixture

    def upload(self, data=None, headers=None, path="/api/avatar/upload/night"):
        values = {
            "Host": "gm.example.test",
            "X-Forwarded-Proto": "https",
            "X-Real-IP": "192.0.2.1",
            "Cookie": self.fixture.cookie or "",
            "Origin": "https://gm.example.test",
            "X-Briefing-CSRF": self.fixture.csrf or "",
            "Content-Type": "application/octet-stream",
        }
        values.update(headers or {})
        request = Request(
            f"http://127.0.0.1:{self.fixture.server.server_port}" + path,
            data=portrait() if data is None else data,
            headers=values,
        )
        try:
            response = self.fixture.opener.open(request, timeout=5)
        except HTTPError as error:
            response = error
        with response:
            return response.status, json.load(response)

    def test_upload_image_and_selection_cross_gateway_without_model_calls(self):
        self.fixture.permanent()
        status, settings = self.upload()
        self.assertEqual(status, 201)
        url = settings["avatars"][-1]["night"]
        status, headers, raw = self.fixture.request(url)
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Type"], "image/png")
        self.assertEqual(headers["Cache-Control"], "no-store")
        self.assertTrue(raw.startswith(b"\x89PNG\r\n\x1a\n"))
        self.assertEqual(
            json.loads(self.fixture.request("/api/avatar")[2])["avatar"], "custom"
        )
        self.assertEqual(self.fixture.request("/api/avatar", {"avatar": "f1"})[0], 200)
        self.assertEqual(
            self.fixture.request("/api/avatar", {"avatar": "custom"})[0], 200
        )
        self.assertEqual(self.backend_fixture.chamber.calls, [])
        self.assertIsNone(self.fixture.gateway.ticket())
        self.assertEqual(
            self.fixture.request("/api/avatar/image/" + "0" * 64 + ".png")[0], 404
        )
        status, settings = self.upload(path="/api/avatar/upload/profile")
        self.assertEqual(status, 201)
        self.assertEqual(
            self.fixture.request(settings["avatars"][-1]["profile"])[0], 200
        )
        self.assertEqual(self.upload(path="/api/avatar/upload/evening")[0], 400)

    def test_authentication_csrf_origin_and_size_limits(self):
        self.assertEqual(self.upload()[0], 403)
        self.fixture.permanent()
        for headers in (
            {"Origin": "https://evil.test"},
            {"X-Briefing-CSRF": "wrong"},
            {"Cookie": ""},
        ):
            self.assertEqual(self.upload(headers=headers)[0], 403)
        self.assertEqual(
            self.upload(b"", {"Content-Length": str(MAX_AVATAR_BYTES + 1)})[0], 413
        )
        self.assertEqual(self.upload(b"<svg/>")[0], 400)
        self.assertNotIn("custom", self.backend_fixture.app.avatar_sources())

    def test_image_urls_are_served_only_from_the_owners_backend(self):
        self.fixture.permanent()
        url = self.upload()[1]["avatars"][-1]["night"]
        runtime = self.fixture.root / "bob"
        runtime.mkdir()
        (runtime / "profile.md").write_text(
            "timezone: Europe/London\nsecretary_language: English\n"
        )
        servers, ready, key = [], threading.Event(), secrets.token_urlsafe(32)

        def server(*args):
            servers.append(QuickServer(*args))
            ready.set()
            return servers[-1]

        with (
            patch("goodmorning.web.briefing_server.ThreadingHTTPServer", server),
            patch("builtins.print"),
        ):
            threading.Thread(
                target=serve_live,
                args=(BrowserApp(runtime, FakeChamber()), 0),
                kwargs={
                    "gateway_key": key,
                    "public_origins": ("https://gm.example.test",),
                },
                daemon=True,
            ).start()
            self.assertTrue(ready.wait(2))
        self.addCleanup(servers[0].server_close)
        self.addCleanup(servers[0].shutdown)
        registry = self.fixture.root / "backends.json"
        registry.write_text(
            json.dumps(
                {
                    **json.loads(registry.read_text()),
                    self.fixture.other: {"port": servers[0].server_port, "key": key},
                }
            )
        )
        with self.fixture.store.db() as db:
            db.execute("UPDATE users SET temporary=0 WHERE id=?", (self.fixture.other,))
        bob = session_cookie(self.fixture, self.fixture.other)
        self.assertEqual(
            json.loads(self.fixture.request("/api/avatar", headers={"Cookie": bob})[2])[
                "avatar"
            ],
            "f1",
        )
        self.assertEqual(self.fixture.request(url, headers={"Cookie": bob})[0], 404)
        self.assertEqual(self.fixture.request(url)[0], 200)


if __name__ == "__main__":
    unittest.main()
