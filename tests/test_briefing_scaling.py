"""Bounded caches and storage/HTTP reuse contracts for native editions."""

import base64
import gzip
import hashlib
import importlib.util
import io
import json
import re
import sys
import tempfile
import unittest
from datetime import UTC, datetime
from pathlib import Path
from unittest.mock import patch
from urllib.error import HTTPError
from urllib.request import Request, urlopen

from support import TEMP_ROOT, HTTPFixture

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from test_briefing_web import GM

from goodmorning.briefings import briefing_images as images
from goodmorning.briefings import briefing_web as web
from goodmorning.web.briefing_resources import ByteCache, Resources, accepts_gzip
from goodmorning.web.briefing_server import BrowserApp


class ResourceTests(unittest.TestCase):
    def test_saved_page_cache_reuses_html_and_invalidates_records_dates_and_language(
        self,
    ):
        from goodmorning.web import language as ui

        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            root = Path(directory)
            (root / "daily").mkdir()
            (root / "profile.md").write_text("timezone: Europe/London\n")
            source = root / "daily/2034-03-17.gm.json"
            source.write_text(GM)
            app = BrowserApp(root, now=lambda: datetime(2034, 3, 17, 12, tzinfo=UTC))
            with patch.object(ui, "page", wraps=ui.page) as render:
                first = app.page("2034-03-17", "gm", False)
                self.assertIs(app.page("2034-03-17", "gm", False), first)
                self.assertEqual(render.call_count, 1)
                app.page("2034-03-17", "gm", True)
                self.assertEqual(render.call_count, 2)
                token = ui.CURRENT.set("zh-CN")
                try:
                    app.page("2034-03-17", "gm", False)
                finally:
                    ui.CURRENT.reset(token)
                self.assertEqual(render.call_count, 3)
                source.write_text(GM.replace("Good morning", "Different greeting"))
                self.assertNotEqual(app.page("2034-03-17", "gm", False), first)
                self.assertEqual(render.call_count, 4)
                (root / "daily/2034-03-16.gm.json").write_text(GM)
                app.page("2034-03-17", "gm", False)
                self.assertEqual(render.call_count, 5)
                app.now = lambda: datetime(2034, 3, 18, 12, tzinfo=UTC)
                app.page("2034-03-17", "gm", False)
                self.assertEqual(render.call_count, 6)

    def test_changed_profile_timezone_is_reloaded(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            root = Path(directory)
            (root / "daily").mkdir()
            (root / "profile.md").write_text("timezone: Europe/London\n")
            app = BrowserApp(root, now=lambda: datetime(2034, 3, 17, 12, tzinfo=UTC))
            app.today()
            self.assertEqual(app.zone, "Europe/London")
            (root / "profile.md").write_text("timezone: Asia/Tokyo\n")
            app.today()
            self.assertEqual(app.zone, "Asia/Tokyo")

    def test_gzip_quality_negotiation(self):
        for header in ("gzip", "br, gzip;q=.5", "*;q=1"):
            self.assertTrue(accepts_gzip(header))
        for header in ("", "br", "gzip;q=0, *;q=1", "gzip;q=broken", "gzip;q=2"):
            self.assertFalse(accepts_gzip(header))

    def test_byte_cache_evicts_by_size_and_recency(self):
        cache = ByteCache(10, 2)
        cache.put("a", b"aaaa", 4)
        cache.put("b", b"bbbb", 4)
        self.assertEqual(cache.get("a"), b"aaaa")
        cache.put("c", b"cccc", 4)
        self.assertIsNone(cache.get("b"))
        self.assertLessEqual(cache.size, 10)
        cache.put("huge", b"x" * 20, 20)
        self.assertIsNone(cache.get("huge"))

    def test_asset_urls_are_identical_across_instances_and_font_is_shared(self):
        one = Resources(web.ASSETS)
        two = Resources(web.ASSETS)
        self.assertEqual(one.urls, two.urls)
        css = one.paths[one.urls["briefing.css"]]
        self.assertIn(one.urls["fonts/lora-italic.woff2"].encode(), css.data)
        self.assertEqual(gzip.decompress(css.compressed), css.data)

    def test_desk_icons_are_embedded_in_the_stylesheets(self):
        resources = Resources(web.ASSETS)
        from goodmorning.web.briefing_resources import DESK_ICON_TYPES

        for name in DESK_ICON_TYPES:
            resource = resources.alias("/" + name)
            self.assertEqual(resource.mime, DESK_ICON_TYPES[name])
            self.assertTrue(
                resource.data.startswith(
                    b"\x89PNG" if name.endswith(".png") else b"<svg"
                ),
                name,
            )
        for name in ("briefing.css", "schedule.css"):
            css = resources.alias("/" + name).data
            # Inline, so a navigation paints its icons with the stylesheet instead of fetching each one after it.
            self.assertNotIn(b"icons/desk-", css)
            schedule = resources.alias("/icons/desk-schedule.svg").data
            self.assertIn(
                b'url("data:image/svg+xml;base64,' + base64.b64encode(schedule) + b'")',
                css,
            )

    def test_generation_icons_are_hashed_and_served(self):
        from goodmorning.briefings.briefing_web import loader_scene
        from goodmorning.web.briefing_resources import GEN_ICON_TYPES

        resources = Resources(web.ASSETS)
        for name, mime in GEN_ICON_TYPES.items():
            resource = resources.alias("/" + name)
            self.assertIsNotNone(resource, name)
            self.assertEqual(resource.mime, mime)
            self.assertTrue(resource.data.startswith(b"\x89PNG"), name)
            self.assertIn(resources.urls[name], resources.paths)
        for layout, expected in (
            ("weather", "weather"),
            ("tomorrow", "schedule"),
            ("reminders", "attention"),
            ("notes", "attention"),
            ("must-do", "tasks"),
            ("nice-to-do", "tasks"),
            ("still-open", "tasks"),
            ("unknown", "tasks"),
        ):
            self.assertEqual(loader_scene(layout), expected)

    def test_svg_resources_are_precompressed_with_gzip(self):
        resources = Resources(web.ASSETS)
        grass = resources.alias("/grass-block-day.svg")
        self.assertIsNotNone(grass)
        self.assertEqual(grass.mime, "image/svg+xml")
        self.assertLess(len(grass.compressed), len(grass.data) // 4)
        self.assertEqual(gzip.decompress(grass.compressed), grass.data)


class TransportTests(HTTPFixture):
    def test_assets_compress_and_revalidate_without_caching_private_pages(self):
        with urlopen(self.address + "/gm") as response:
            page = response.read().decode()
            self.assertEqual(response.headers["Cache-Control"], "no-store")
        # The update pill is in the first HTML, so the top row doesn't shift once update.js has checked.
        self.assertIn('id="site-update-toggle"', page)
        path = re.search(r'href="([^\"]+/briefing.css)"', page)[1]
        with urlopen(
            Request(self.address + path, headers={"Accept-Encoding": "gzip"})
        ) as response:
            data = response.read()
            etag = response.headers["ETag"]
            self.assertEqual(response.headers["Content-Encoding"], "gzip")
            self.assertIn("immutable", response.headers["Cache-Control"])
            self.assertIn(b"@font-face", gzip.decompress(data))
        with self.assertRaises(HTTPError) as caught:
            urlopen(
                Request(
                    self.address + path,
                    headers={"Accept-Encoding": "gzip", "If-None-Match": etag},
                )
            )
        self.assertEqual(caught.exception.code, 304)
        caught.exception.close()
        with urlopen(
            Request(self.address + path, headers={"Accept-Encoding": "gzip;q=0"})
        ) as response:
            self.assertIsNone(response.headers.get("Content-Encoding"))
        with urlopen(Request(self.address + path, method="HEAD")) as response:
            self.assertEqual(response.read(), b"")

    def test_html_with_language_or_generation_secrets_does_not_compress(self):
        (self.root / "daily" / f"{self.date}.gm.json").write_text(GM)
        with urlopen(
            Request(self.address + "/gm", headers={"Accept-Encoding": "gzip"})
        ) as response:
            self.assertIsNone(response.headers["Content-Encoding"])
            page = response.read().decode()
            self.assertIn(self.csrf, page)
            self.assertEqual(response.headers["Cache-Control"], "no-store")
        with urlopen(
            Request(self.address + "/gn", headers={"Accept-Encoding": "gzip"})
        ) as response:
            self.assertIsNone(response.headers.get("Content-Encoding"))
            self.assertIn(self.csrf, response.read().decode())

    def test_briefing_server_serves_http11_content_length_gzip_svg_and_bounded_queue(
        self,
    ):
        import socket
        from urllib.parse import urlsplit

        from goodmorning.web.briefing_server import ThreadingHTTPServer

        self.assertGreaterEqual(ThreadingHTTPServer.request_queue_size, 64)

        parsed = urlsplit(self.address)
        with socket.create_connection(
            (parsed.hostname, parsed.port), timeout=5
        ) as sock:
            sock.sendall(
                f"GET /grass-block-day.svg HTTP/1.1\r\n"
                f"Host: {parsed.netloc}\r\n"
                f"Accept-Encoding: gzip\r\n\r\n".encode()
            )
            chunks = []
            while True:
                chunk = sock.recv(65536)
                if not chunk:
                    break
                chunks.append(chunk)
        raw = b"".join(chunks)
        head, body = raw.split(b"\r\n\r\n", 1)
        lines = head.decode("iso-8859-1").split("\r\n")
        self.assertTrue(lines[0].startswith("HTTP/1.1 200 "), lines[0])
        headers = {
            name.lower(): value.strip()
            for line in lines[1:]
            for name, _, value in [line.partition(":")]
        }
        self.assertEqual(headers["content-type"], "image/svg+xml")
        self.assertEqual(headers["content-encoding"], "gzip")
        self.assertEqual(int(headers["content-length"]), len(body))
        self.assertEqual(headers["connection"].lower(), "close")
        self.assertTrue(gzip.decompress(body).startswith(b"<svg"))

        # Reject Transfer-Encoding on JSON POST consistently with upload routes.
        with socket.create_connection(
            (parsed.hostname, parsed.port), timeout=5
        ) as sock:
            sock.sendall(
                f"POST /api/language HTTP/1.1\r\n"
                f"Host: {parsed.netloc}\r\n"
                f"Origin: {self.address}\r\n"
                f"X-Briefing-CSRF: {self.csrf}\r\n"
                f"Content-Type: application/json\r\n"
                f"Transfer-Encoding: chunked\r\n"
                f"Content-Length: 17\r\n\r\n"
                f'{{"language":"en"}}'.encode()
            )
            rejected = sock.recv(4096)
        self.assertTrue(rejected.startswith(b"HTTP/1.1 400 "), rejected[:80])

        # Verify bounded concurrency returns 503 cleanly when all worker slots are busy.
        from http.server import BaseHTTPRequestHandler

        bounded = ThreadingHTTPServer(("127.0.0.1", 0), BaseHTTPRequestHandler)
        self.addCleanup(bounded.server_close)
        bounded.request_wait_seconds = 0
        left, right = socket.socketpair()
        self.addCleanup(left.close)
        self.addCleanup(right.close)
        with (
            patch.object(bounded, "slots") as slots,
            patch.object(bounded, "finish_request") as dispatch,
        ):
            slots.acquire.return_value = False
            bounded.process_request(left, ("127.0.0.1", 12345))
            overload = right.recv(2048)
            self.assertIn(b"HTTP/1.1 503 Service Unavailable", overload)
            self.assertIn(b"Retry-After: 1", overload)
            slots.acquire.assert_called_once_with(timeout=0)
            slots.release.assert_not_called()
            dispatch.assert_not_called()


@unittest.skipUnless(importlib.util.find_spec("PIL"), "Optional Pillow dependency")
class ImageReuseTests(unittest.TestCase):
    def test_failed_images_cool_down_then_recover_without_losing_other_edition(self):
        from PIL import Image

        payload = io.BytesIO()
        Image.new("RGB", (64, 48), "navy").save(payload, format="PNG")
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
            root = Path(folder)
            cache = root / "2034-03-17"
            pool = root / "objects"
            url = "https://example.org/story"
            other = "https://example.org/evening"

            def replies(url, *args):
                return (
                    (payload.getvalue(), "image/png", url)
                    if url.endswith(".png")
                    else (
                        b'<meta property="og:image" content="/photo.png">',
                        "text/html",
                        url,
                    )
                )

            with (
                patch.object(images.time, "time", return_value=1000),
                patch.object(
                    images,
                    "fetch_public",
                    side_effect=TimeoutError("Synthetic timeout"),
                ) as fetch,
            ):
                failed = images.cache_previews([url], cache, pool)
                self.assertEqual(failed[url]["status"], "unavailable")
                self.assertEqual(fetch.call_count, 1)
                images.cache_previews([url], cache, pool)
                self.assertEqual(fetch.call_count, 1)
            with (
                patch.object(images.time, "time", return_value=4601),
                patch.object(images, "fetch_public", side_effect=replies),
            ):
                recovered = images.cache_previews([url], cache, pool)
                images.cache_previews([other], cache, pool)
            self.assertEqual(recovered[url]["status"], "cached")
            self.assertEqual(
                set(json.loads((cache / "manifest.json").read_text())), {url, other}
            )
            self.assertEqual(len(list(pool.glob("*.webp"))), 1)

    def test_network_budget_is_shared(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
            urls = ["https://example.org/" + str(i) for i in range(40)]
            ticks = iter(
                [0]
            )  # The 24s budget starts at 0; every later check is past it.
            with (
                patch.object(
                    images.time, "monotonic", side_effect=lambda: next(ticks, 25)
                ),
                patch.object(
                    images,
                    "fetch_public",
                    side_effect=AssertionError("Budget exhausted"),
                ) as fetch,
            ):
                result = images.cache_previews(urls, Path(folder))
            self.assertEqual(len(result), 32)
            fetch.assert_not_called()

    def test_responsive_derivatives_stay_in_memory_and_keep_original(self):
        from PIL import Image

        payload = io.BytesIO()
        Image.new("RGB", (640, 360), "navy").save(payload, format="WEBP")
        data = payload.getvalue()
        name = hashlib.sha256(data).hexdigest() + ".webp"
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
            root = Path(folder)
            (root / "daily").mkdir()
            (root / "profile.md").write_text("timezone: Europe/London\n")
            cache = root / "browser-images/2034-03-17"
            cache.mkdir(parents=True)
            (cache / name).write_bytes(data)
            url = "https://example.org/story?a=1&b=2"
            (cache / "manifest.json").write_text(
                json.dumps(
                    {url: {"status": "cached", "file": name, "sha256": name[:64]}}
                )
            )
            (root / "daily/2034-03-17.gm.json").write_text(GM)
            app = BrowserApp(root, now=lambda: datetime(2034, 3, 17, 12, tzinfo=UTC))
            before = {p for p in root.rglob("*") if p.is_file()}
            page = app.page("2034-03-17", "gm", False).decode()
            self.assertIn('srcset="/media/thumb-v1/' + name, page)
            with Image.open(io.BytesIO(app.thumbnail(name))) as small:
                self.assertEqual(small.size, (320, 180))
            self.assertEqual(app.image(name), data)
            self.assertEqual(before, {p for p in root.rglob("*") if p.is_file()})

    def test_same_article_and_identical_images_share_one_object_across_days(self):
        from PIL import Image

        payload = io.BytesIO()
        Image.new("RGB", (640, 480), "navy").save(payload, format="PNG")
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
            root = Path(folder)
            pool = root / "objects"
            url = "https://example.org/article"
            replies = [
                (b'<meta property="og:image" content="/photo.png">', "text/html", url),
                (payload.getvalue(), "image/png", "https://example.org/photo.png"),
            ]
            with patch.object(images, "fetch_public", side_effect=replies):
                one = images.cache_previews([url], root / "2034-03-17", pool)
            with patch.object(
                images,
                "fetch_public",
                side_effect=AssertionError("Repeated article should not refetch"),
            ):
                two = images.cache_previews([url], root / "2034-03-18", pool)
            self.assertEqual(one, two)
            self.assertEqual(len(list(pool.glob("*.webp"))), 1)
            self.assertEqual(list((root / "2034-03-17").glob("*.webp")), [])
            self.assertEqual(
                len(images.cached_previews(root / "2034-03-18", [url])[1]), 1
            )
            with patch.object(images, "fetch_public", side_effect=replies):
                images.cache_previews(
                    ["https://example.org/different-article"], root / "2034-03-19", pool
                )
            self.assertEqual(len(list(pool.glob("*.webp"))), 1)

    def test_corrupt_manifest_does_not_break_briefing(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
            root = Path(folder)
            for data in (
                "not json",
                "[]",
                '{"https://example.org":42}',
                '{"https://example.org":{"status":"cached","file":42}}',
            ):
                (root / "manifest.json").write_text(data)
                self.assertEqual(
                    images.cached_previews(root, ["https://example.org"]), ({}, {})
                )


if __name__ == "__main__":
    unittest.main()
