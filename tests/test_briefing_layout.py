"""Rich layouts and publisher-image boundaries, with synthetic data only."""

import concurrent.futures
import hashlib
import importlib.util
import io
import json
import socket
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from support import TEMP_ROOT

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
from goodmorning.briefings import briefing_document as native
from goodmorning.briefings import briefing_images as images
from goodmorning.briefings import briefing_layout as layout


class RichLayoutTests(unittest.TestCase):
    def test_agenda_preserves_dates_times_and_every_detail(self):
        rendered = native.render_block(
            [
                "agenda",
                [
                    [
                        "Mon 2026-10-12",
                        "09:00–11:00",
                        "Teaching",
                        "Room A",
                        "Bring notes; owner Ada",
                    ],
                    [
                        "Tue 2026-10-13",
                        "TBC",
                        "Seminar",
                        "Online",
                        "Read brief; owner Sam",
                    ],
                ],
            ],
            {},
        )
        for value in (
            "Mon 2026-10-12",
            "Tue 2026-10-13",
            "09:00–11:00",
            "TBC",
            "Teaching",
            "Room A",
            "Bring notes",
            "Ada",
            "Seminar",
            "Online",
            "Read brief",
            "Sam",
        ):
            self.assertIn(value, rendered)
        self.assertEqual(rendered.count('class="agenda-event"'), 2)
        self.assertNotIn("<table>", rendered)

    def test_unfamiliar_tables_keep_accessible_original(self):
        rendered = native.render_block(
            ["table", ["Model", "Score"], [["A", "0.9"]]], {}
        )
        self.assertIn('class="table-scroll"', rendered)
        self.assertIn("<th>Model</th>", rendered)
        self.assertIn("<td>0.9</td>", rendered)

    def test_weather_values_are_explicit_not_inferred_from_prose(self):
        rendered = native.render_block(
            [
                "weather",
                [
                    ["temperature", None, "Range 9.7–15.2°C."],
                    ["warning", None, "High wind: stay indoors."],
                ],
            ],
            {},
        )
        self.assertNotIn('class="weather-value"', rendered)
        self.assertIn("High wind: stay indoors.", rendered)
        self.assertIn('class="weather-tile other"', rendered)

    def test_news_keeps_full_summary_all_sources_and_honest_fallback(self):
        content = [
            "news",
            "AI",
            [
                [
                    "Headline",
                    "Complete summary, including the warning.",
                    [["Publisher", "https://example.org/a"]],
                ]
            ],
        ]
        fallback = native.render_block(content, {})
        for value in (
            "Headline",
            "Complete summary, including the warning.",
            "Publisher",
        ):
            self.assertIn(value, fallback)
        self.assertIn(
            '<li class="news-card text-only"><div class="news-copy">', fallback
        )
        self.assertNotIn("<figure", fallback)
        rendered = native.render_block(
            content,
            {
                "https://example.org/a": {
                    "src": "media/" + "a" * 64 + ".webp",
                    "alt": "A & B",
                }
            },
        )
        self.assertIn('loading="lazy"', rendered)
        self.assertIn('alt="A &amp; B"', rendered)
        self.assertRegex(
            rendered,
            r'<li class="news-card"><figure class="news-visual"><img [^>]*><figcaption>.*Publisher.*</figcaption>',
        )
        self.assertNotIn("text-only", rendered)

    def test_task_split_preserves_status_wording_and_nested_markup(self):
        rendered = native.render_block(
            [
                "tasks",
                [
                    ["open", "Ranking — with a dash", "Due tomorrow."],
                    ["done", "Confirmed task.", "User confirmed."],
                ],
            ],
            {},
        )
        for value in (
            "Ranking — with a dash",
            "Due tomorrow.",
            "Confirmed task.",
            'aria-label="Not completed"',
            'aria-label="Completed"',
        ):
            self.assertIn(value, rendered)
        self.assertIn('class="task-title"', rendered)
        self.assertIn('class="task-detail"', rendered)

    def test_country_flags_use_explicit_categories(self):
        for country, label in [
            ("CN", "China"),
            ("GB", "United Kingdom"),
            ("US", "United States"),
            ("CA", "Canada"),
            ("AU", "Australia"),
        ]:
            flag = layout.category_icon("National — " + country)
            self.assertIn('class="country-flag"', flag)
            self.assertIn('aria-label="' + label + '"', flag)
        self.assertIn('class="data-icon"', layout.category_icon("World"))
        self.assertIn('class="country-code"', layout.category_icon("National — XX"))


class PublisherBoundaryTests(unittest.TestCase):
    def test_metadata_prefers_publisher_image_and_keeps_alt(self):
        parser = images.PreviewMetadata()
        parser.feed(
            '<meta name="twitter:image" content="/twitter.jpg"><meta property="og:image" content="/photo.jpg"><meta property="og:image:alt" content="The scene">'
        )
        self.assertEqual(parser.image, "/photo.jpg")
        self.assertEqual(parser.alt, "The scene")

    def test_metadata_keeps_the_first_image_and_tolerates_valueless_attributes(self):
        parser = images.PreviewMetadata()
        parser.feed(
            '<meta property><meta name="og:image" content><meta property="og:image" content="/main.jpg">'
            '<meta property="og:image" content="/alternate.jpg">'
        )
        self.assertEqual(parser.image, "/main.jpg")
        self.assertEqual(parser.alt, "Publisher article preview")

    def test_chinese_urls_and_gbk_pages_are_readable(self):
        self.assertEqual(
            images.ascii_url("https://www.dw.com/zh/台湾民主/a-1?maca=chi&q=中"),
            "https://www.dw.com/zh/%E5%8F%B0%E6%B9%BE%E6%B0%91%E4%B8%BB/a-1?maca=chi&q=%E4%B8%AD",
        )
        self.assertEqual(
            images.ascii_url("https://example.org/a%20b?x=1#top"),
            "https://example.org/a%20b?x=1",
        )
        self.assertEqual(
            images.ascii_url("https://例子.中国/a"), "https://xn--fsqu00a.xn--fiqs8s/a"
        )
        for bad in (
            "http://例子.中国/a",
            "https://user:pass@例子.中国/a",
            "https://user@例子.中国/a",
            "https://例子.中国:8443/a",
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                images.ascii_url(bad)
        page = '<meta charset="gbk"><meta property="og:image:alt" content="台风过后">'.encode(
            "gbk"
        )
        parser = images.PreviewMetadata()
        parser.feed(images.page_text(page, "text/html"))
        self.assertEqual(parser.alt, "台风过后")
        self.assertEqual(
            images.page_text("中".encode("gb2312"), "text/html; charset=GB2312"), "中"
        )

    @unittest.skipUnless(
        importlib.util.find_spec("PIL"), "Optional Pillow dependency not installed"
    )
    def test_feed_image_replaces_a_refusing_page_and_the_host_is_not_retried(self):
        from PIL import Image

        payload = io.BytesIO()
        Image.new("RGB", (64, 48), "green").save(payload, format="PNG")
        first, second, plain = (
            "https://slow.example/a",
            "https://slow.example/b",
            "https://other.example/c",
        )
        hints = {
            first: "https://img.example/a.png",
            second: "https://img.example/b.png",
        }

        def fetch(url, limit, deadline):
            if url.startswith("https://slow.example/"):
                raise TimeoutError("The read operation timed out")
            if url == plain:
                return b"<p>No metadata</p>", "text/html; charset=utf-8", url
            return payload.getvalue(), "image/png", url

        with (
            tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory,
            patch.object(images, "fetch_public", side_effect=fetch) as fetched,
            patch.object(
                images,
                "ThreadPoolExecutor",
                lambda max_workers: concurrent.futures.ThreadPoolExecutor(1),
            ),
        ):
            receipt = images.cache_previews(
                [first, second, plain], Path(directory), hints=hints
            )
        self.assertEqual(
            [receipt[url]["status"] for url in (first, second)], ["cached", "cached"]
        )
        self.assertEqual(receipt[first]["image_source"], "feed")
        self.assertEqual(receipt[plain]["status"], "unavailable")
        self.assertEqual(
            [call.args[0] for call in fetched.call_args_list],
            [first, hints[first], hints[second], plain],
        )

    def test_private_protocols_addresses_and_credentials_are_refused(self):
        for url in (
            "http://example.org/a",
            "file:///etc/passwd",
            "https://user:secret@example.org/a",
            "https://example.org:8443/a",
        ):
            with self.subTest(url=url), self.assertRaises(ValueError):
                images.public_target(url)
        for address in (
            "127.0.0.1",
            "10.0.0.2",
            "169.254.169.254",
            "::1",
            "192.168.1.2",
        ):
            answer = [(socket.AF_INET, socket.SOCK_STREAM, 6, "", (address, 443))]
            with (
                patch.object(images.socket, "getaddrinfo", return_value=answer),
                self.assertRaises(ValueError),
            ):
                images.public_target("https://example.org/a")

    def test_private_redirect_is_refused_before_second_connection(self):
        answer = [(socket.AF_INET, socket.SOCK_STREAM, 6, "", ("93.184.216.34", 443))]
        response = unittest.mock.Mock(status=302)
        response.getheader.return_value = "http://127.0.0.1/private"
        connection = unittest.mock.Mock()
        connection.getresponse.return_value = response
        with (
            patch.object(images.socket, "getaddrinfo", return_value=answer),
            patch.object(images, "PinnedHTTPS", return_value=connection) as constructor,
        ):
            with self.assertRaises(ValueError):
                images.fetch_public(
                    "https://example.org/a", 1000, time.monotonic() + 10
                )
            self.assertEqual(constructor.call_count, 1)

    @unittest.skipUnless(
        importlib.util.find_spec("PIL"), "Optional Pillow dependency not installed"
    )
    def test_raster_cache_validates_hash_and_manifest_paths(self):
        from PIL import Image

        payload = io.BytesIO()
        Image.new("RGB", (800, 400), "blue").save(payload, format="PNG")
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            root = Path(directory)
            url = "https://example.org/story"
            responses = [
                (b'<meta property="og:image" content="/photo.png">', "text/html", url),
                (payload.getvalue(), "image/png", "https://example.org/photo.png"),
            ]
            with patch.object(images, "fetch_public", side_effect=responses) as fetch:
                receipt = images.cache_previews([url], root)
                self.assertEqual(fetch.call_count, 2)
            self.assertEqual(receipt[url]["status"], "cached")
            self.assertEqual(
                (receipt[url]["width"], receipt[url]["height"]), (640, 320)
            )
            # Responsive hot reads parse WebP headers directly without invoking Pillow.
            with patch.object(
                Image, "open", side_effect=AssertionError("should not decode")
            ):
                resp_selected, resp_files = images.cached_previews(
                    root, [url, url], responsive=True
                )
            self.assertEqual(resp_selected[url]["width"], 640)
            self.assertEqual(resp_selected[url]["height"], 320)
            self.assertEqual(resp_selected[url]["small_width"], 320)
            self.assertEqual(len(resp_files), 1)
            # Tampered manifest dimensions cannot spoof the verified blob's real dimensions.
            tampered = {**receipt, url: {**receipt[url], "width": 100, "height": 50}}
            (root / "manifest.json").write_text(json.dumps(tampered))
            with patch.object(
                Image, "open", side_effect=AssertionError("should not decode")
            ):
                checked_selected, _ = images.cached_previews(
                    root, [url], responsive=True
                )
            self.assertEqual(
                (checked_selected[url]["width"], checked_selected[url]["height"]),
                (640, 320),
            )
            # An oversized WebP blob (exceeding 640x480) is rejected even if manifest claims small dims.
            import hashlib

            big_buf = io.BytesIO()
            Image.new("RGB", (700, 400), "red").save(big_buf, format="WEBP")
            big_bytes = big_buf.getvalue()
            big_sha = hashlib.sha256(big_bytes).hexdigest()
            (root / (big_sha + ".webp")).write_bytes(big_bytes)
            spoofed = {
                url: {
                    "status": "cached",
                    "file": big_sha + ".webp",
                    "sha256": big_sha,
                    "width": 320,
                    "height": 200,
                    "alt": "Oversized",
                }
            }
            (root / "manifest.json").write_text(json.dumps(spoofed))
            self.assertEqual(
                images.cached_previews(root, [url], responsive=True), ({}, {})
            )
            # Lossless VP8L and extended VP8X WebP headers also parse without Pillow.
            for label, save_kwargs in (
                ("lossless", {"lossless": True}),
                ("extended", {"icc_profile": b"\x00" * 64}),
            ):
                buf = io.BytesIO()
                Image.new("RGBA", (320, 180), (10, 20, 30, 255)).save(
                    buf, format="WEBP", **save_kwargs
                )
                self.assertEqual(
                    images._webp_dimensions(buf.getvalue()), (320, 180), label
                )
            # Restore original manifest for subsequent corruption checks.
            (root / "manifest.json").write_text(json.dumps(receipt))
            selected, files = images.cached_previews(root, [url])
            self.assertEqual(len(selected), 1)
            self.assertEqual(len(files), 1)
            asset = root / receipt[url]["file"]
            asset.write_bytes(b"changed")
            self.assertEqual(images.cached_previews(root, [url]), ({}, {}))
            receipt[url]["file"] = "../profile.md"
            (root / "manifest.json").write_text(json.dumps(receipt))
            self.assertEqual(images.cached_previews(root, [url]), ({}, {}))

    @unittest.skipUnless(
        importlib.util.find_spec("PIL"), "Optional Pillow dependency not installed"
    )
    def test_invalid_manifest_or_symlinked_cache_is_preserved_without_fetching(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            root = Path(directory) / "cache"
            root.mkdir()
            manifest = root / "manifest.json"
            for data in (b"[]", b"not json", b'{"x":"' + b"a" * 100_001 + b'"}'):
                manifest.write_bytes(data)
                with (
                    self.subTest(size=len(data)),
                    patch.object(images, "fetch_public") as fetch,
                    self.assertRaises(ValueError),
                ):
                    images.cache_previews(["https://example.org/story"], root)
                fetch.assert_not_called()
                self.assertEqual(manifest.read_bytes(), data)
            outside = Path(directory) / "outside.json"
            outside.write_text("{}")
            manifest.unlink()
            manifest.symlink_to(outside)
            linked = Path(directory) / "linked"
            linked.symlink_to(root, target_is_directory=True)
            for cache in (root, linked):
                with (
                    self.subTest(cache=cache.name),
                    patch.object(images, "fetch_public") as fetch,
                    self.assertRaises(ValueError),
                ):
                    images.cache_previews(["https://example.org/story"], cache)
                fetch.assert_not_called()
            self.assertEqual(outside.read_text(), "{}")

    def test_corrupt_existing_image_object_is_not_overwritten(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            data = b"RIFF\0\0\0\0WEBP replacement"
            target = Path(directory) / (hashlib.sha256(data).hexdigest() + ".webp")
            target.write_bytes(b"corrupt")
            with self.assertRaises(ValueError):
                images.store_image(Path(directory), target.name, data)
            self.assertEqual(target.read_bytes(), b"corrupt")

    def test_store_image_writes_atomically_0600_and_skips_valid_existing(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            root = Path(directory)
            data = b"RIFF\x04\x00\x00\x00WEBPvalid"
            name = hashlib.sha256(data).hexdigest() + ".webp"
            images.store_image(root, name, data)
            target = root / name
            self.assertEqual(target.read_bytes(), data)
            self.assertEqual(oct(target.stat().st_mode & 0o777), "0o600")
            self.assertEqual([p.name for p in root.iterdir()], [name])
            inode = target.stat().st_ino
            images.store_image(root, name, data)
            self.assertEqual(target.stat().st_ino, inode)

    @unittest.skipUnless(
        importlib.util.find_spec("PIL"), "Optional Pillow dependency not installed"
    )
    def test_cache_previews_case_insensitive_types_and_prunes_expired_unavailable(self):
        from PIL import Image

        payload = io.BytesIO()
        Image.new("RGB", (64, 48), "red").save(payload, format="PNG")
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            root = Path(directory)
            # Pre-populate manifest just under 100_000 bytes with expired unavailable entries
            # so adding one new entry would exceed 100_000 bytes unless expired entries are pruned.
            expired = {
                f"https://old.example/{i:04d}": {
                    "status": "unavailable",
                    "reason": "x" * 150,
                    "retry_after": 1.0,
                }
                for i in range(430)
            }
            active = {
                "https://recent.example/fail": {
                    "status": "unavailable",
                    "reason": "timeout",
                    "retry_after": time.time() + 1800,
                }
            }
            initial = json.dumps({**expired, **active}, separators=(",", ":"))
            self.assertGreater(len(initial.encode()), 99_800)
            self.assertLessEqual(len(initial.encode()), 100_000)
            (root / "manifest.json").write_text(initial)
            url = "https://example.org/upper"
            responses = [
                (
                    b'<meta property="og:image" content="/pic.png">',
                    "TEXT/HTML; charset=UTF-8",
                    url,
                ),
                (payload.getvalue(), "IMAGE/PNG", "https://example.org/pic.png"),
            ]
            with patch.object(images, "fetch_public", side_effect=responses):
                receipt = images.cache_previews([url], root)
            self.assertEqual(receipt[url]["status"], "cached")
            saved = json.loads((root / "manifest.json").read_text())
            self.assertIn(url, saved)
            self.assertIn("https://recent.example/fail", saved)
            self.assertNotIn("https://old.example/0000", saved)


if __name__ == "__main__":
    unittest.main()
