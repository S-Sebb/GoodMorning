import contextlib
import datetime as dt
import http.client
import io
import json
import sys
import tempfile
import threading
import unittest
import urllib.error
from pathlib import Path
from unittest.mock import patch
from zoneinfo import ZoneInfo

from support import TEMP_ROOT

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.news import news
from goodmorning.news.news_cache import MAX_BYTES, Fetcher, NewsCache, feed_images

DAY = dt.date(2026, 10, 8)
UTC = dt.UTC


def article(
    title="AI company releases new language model",
    url="https://example.com/story",
    section="ai",
):
    return {
        "title": title,
        "url": url,
        "source": "Example",
        "lean": "unrated",
        "published": "2026-10-08T12:00:00+00:00",
        "date": DAY.isoformat(),
        "section": section,
    }


class Response:
    def __init__(self, body=b"data", headers=None):
        self.body, self.headers = body, headers or {}

    def __enter__(self):
        return self

    def __exit__(self, *args):
        pass

    def read(self, size):
        return self.body[:size]


class ParsingTests(unittest.TestCase):
    def parse(self, xml):
        return news.fetch_rss("https://example.com/feed", 1, lambda *args: xml.encode())

    def test_rss_and_cleaning(self):
        items = self.parse("""<rss><channel><item><title>AI &amp; chips</title>
            <link>https://example.com/a</link><pubDate>Thu, 08 Oct 2026 12:00:00 GMT</pubDate>
            </item></channel></rss>""")
        self.assertEqual(items[0]["title"], "AI & chips")
        self.assertEqual(items[0]["published"].hour, 12)

    def test_rdf_dw(self):
        items = self.parse("""<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
            xmlns="http://purl.org/rss/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/">
            <item><title>World headline</title><link>https://dw.com/a</link>
            <dc:date>2026-10-08T12:00:00Z</dc:date></item></rdf:RDF>""")
        self.assertEqual(len(items), 1)
        self.assertEqual(items[0]["published"].date(), DAY)

    def test_atom_alternate_and_updated(self):
        items = self.parse("""<feed xmlns="http://www.w3.org/2005/Atom"><entry>
            <title>AI model</title><link rel="self" href="https://example.com/api"/>
            <link rel="alternate" href="https://example.com/story"/>
            <updated>2026-10-08T12:00:00Z</updated></entry></feed>""")
        self.assertEqual(items[0]["url"], "https://example.com/story")
        self.assertEqual(
            items[0]["published"], dt.datetime(2026, 10, 8, 12, tzinfo=UTC)
        )
        self.assertEqual(items[0]["date_basis"], "updated")

    def test_invalid_feed(self):
        with self.assertRaises(ValueError):
            self.parse("<html><body>blocked</body></html>")

    def test_undated_naive_and_out_of_window_rejected(self):
        items = [
            {"title": "Story", "url": "https://example.com", "published": pub}
            for pub in (
                None,
                dt.datetime(2026, 10, 8),
                dt.datetime(2026, 10, 9, tzinfo=UTC),
            )
        ]
        self.assertEqual(news.bucket(items, "Test", "ai", "unrated", DAY, DAY), [])

    def test_timezone_boundary(self):
        item = {
            "title": "Story",
            "url": "https://example.com",
            "published": "2026-10-09T00:30:00+00:00",
        }
        items = news.bucket(
            [item], "Test", "ai", "unrated", DAY, DAY, ZoneInfo("America/New_York")
        )
        self.assertEqual(items[0]["date"], DAY.isoformat())

    def test_url_tracking_and_invalid_schemes(self):
        self.assertEqual(
            news.canonical_url("https://EXAMPLE.com/a?id=3&utm_source=rss#frag"),
            "https://example.com/a?id=3",
        )
        self.assertEqual(news.canonical_url("javascript:alert(1)"), "")
        self.assertEqual(news.canonical_url("https://user:password@example.com"), "")

    def test_ai_filter(self):
        self.assertTrue(news.is_ai("Claude releases a new model"))
        self.assertTrue(news.is_ai("Machine learning improves climate forecasting"))
        self.assertFalse(
            news.is_ai("What strangers learn from your political donation")
        )
        self.assertFalse(news.is_ai("Airline launches flight"))

    def test_ai_filter_reads_chinese_headlines(self):
        self.assertTrue(news.is_ai("数据中心债券遭抛售 AI发债人面对“达尔文时刻”"))
        self.assertTrue(news.is_ai("某公司发布全新开源大模型"))
        self.assertFalse(news.is_ai("航空公司开通新航线"))
        self.assertFalse(news.is_ai("MAIL service resumes"))

    def test_literal_angle_brackets_survive_and_double_escaped_markup_is_removed(self):
        items = self.parse("""<rss><channel><item><title>Rates: x &lt; y and z &gt; w</title>
            <link>https://example.com/a</link><pubDate>Thu, 08 Oct 2026 12:00:00 GMT</pubDate>
            <description>&amp;lt;p&amp;gt;First.&amp;lt;/p&amp;gt;&lt;p&gt;Second&lt;/p&gt;</description>
            </item></channel></rss>""")
        self.assertEqual(items[0]["title"], "Rates: x < y and z > w")
        self.assertEqual(items[0]["summary"], "First. Second")

    def test_canonical_url_keeps_non_tracking_query_bytes(self):
        self.assertEqual(
            news.canonical_url(
                "https://example.com/s?sid=1&flag&q=a%2Cb&UTM_medium=x&fbclid=y"
            ),
            "https://example.com/s?sid=1&flag&q=a%2Cb",
        )

    def test_feed_images_skip_tracking_pixels(self):
        items = self.parse("""<rss xmlns:media="http://search.yahoo.com/mrss/"
            xmlns:content="http://purl.org/rss/1.0/modules/content/"><channel>
            <item><title>Thumbnail</title><link>https://example.com/a</link>
              <media:thumbnail url="https://img.example.com/small.jpg"/>
              <media:content url="https://img.example.com/large.jpg" medium="image"/></item>
            <item><title>Enclosure</title><link>https://example.com/b</link>
              <enclosure url="https://img.example.com/b.jpg" type="image/jpeg" length="1"/></item>
            <item><title>Inline</title><link>https://example.com/c</link>
              <description>&lt;img src='https://example.com/pixel.png?x=1' /&gt;&lt;img src="//img.example.com/c.jpg" width="640"&gt;</description></item>
            <item><title>Pixel only</title><link>https://example.com/d</link>
              <content:encoded><![CDATA[<img src="https://example.com/t.gif" width="1" height="1">]]></content:encoded></item>
            <item><title>Insecure</title><link>https://example.com/e</link>
              <enclosure url="http://img.example.com/e.jpg" type="image/jpeg"/></item>
            </channel></rss>""")
        self.assertEqual(
            [item.get("image") for item in items],
            [
                "https://img.example.com/large.jpg",
                "https://img.example.com/b.jpg",
                "https://img.example.com/c.jpg",
                None,
                None,
            ],
        )
        dated = news.bucket(
            [{**items[0], "published": dt.datetime(2026, 10, 8, 12, tzinfo=UTC)}],
            "Test",
            "major",
            "unrated",
            DAY,
            DAY,
        )
        self.assertEqual(dated[0]["image"], "https://img.example.com/large.jpg")

    def test_feed_image_accepts_guardian_media_content_and_prefers_widest(self):
        items = self.parse(
            """<rss xmlns:media="http://search.yahoo.com/mrss/"><channel>
            <item><title>Guardian</title><link>https://www.theguardian.com/world/a</link>
              <media:content width="140" url="https://i.guim.co.uk/img/media/abc/2570.jpg?width=140"/>
              <media:content width="460" url="https://i.guim.co.uk/img/media/abc/2570.jpg?width=460"/>
              <media:content width="700" url="https://i.guim.co.uk/img/media/abc/2570.jpg?width=700"/>
            </item>
            <item><title>Video ignored</title><link>https://example.com/video</link>
              <media:content width="1280" medium="video" url="https://cdn.example.com/clip.jpg"/>
              <media:content width="1280" type="audio/mpeg" url="https://cdn.example.com/pod"/>
              <media:content width="1280" url="https://cdn.example.com/stream.m3u8?token=1"/>
              <media:content width="1280" url="https://cdn.example.com/movie.mp4"/>
              <media:thumbnail width="480" url="https://cdn.example.com/poster.jpg"/>
            </item>
            <item><title>Small only</title><link>https://example.com/small</link>
              <media:content width="140" url="https://cdn.example.com/140.jpg"/>
              <media:content width="320" url="https://cdn.example.com/320.jpg"/>
            </item>
            <item><title>Tiny pixel ignored</title><link>https://example.com/tiny</link>
              <media:content width="1" height="1" url="https://cdn.example.com/1px.png"/>
              <media:content url="http://insecure.example.com/a.jpg"/>
              <media:content url="https://cdn.example.com/"""
            + "a" * 2000
            + """.jpg"/>
            </item>
            </channel></rss>"""
        )
        self.assertEqual(
            [item.get("image") for item in items],
            [
                "https://i.guim.co.uk/img/media/abc/2570.jpg?width=700",
                "https://cdn.example.com/poster.jpg",
                "https://cdn.example.com/320.jpg",
                None,
            ],
        )

    def test_feed_image_edge_cases_unicode_zero_medium_atom_and_query_params(self):
        items = self.parse("""<rss xmlns:media="http://search.yahoo.com/mrss/"
            xmlns:atom="http://www.w3.org/2005/Atom"><channel>
            <item><title>Unicode width and zero size</title><link>https://example.com/u</link>
              <media:content width="²" url="https://cdn.example.com/unicode-w.jpg"/>
              <media:content width="0" url="https://cdn.example.com/zero-w.jpg"/>
              <media:content height="0" url="https://cdn.example.com/zero-h.jpg"/>
            </item>
            <item><title>Video medium with image type rejected</title><link>https://example.com/v</link>
              <media:content medium="video" type="image/jpeg" width="1200" url="https://cdn.example.com/video-poster.jpg"/>
              <media:content medium="audio" type="image/png" width="1200" url="https://cdn.example.com/audio-art.png"/>
              <atom:link rel="enclosure" type="image/png" width="1" height="1" href="https://cdn.example.com/tiny-atom.png"/>
              <atom:link rel="enclosure" type="image/jpeg" width="600" href="https://cdn.example.com/good-atom.jpg"/>
            </item>
            <item><title>Inline img query params ignored for width/height</title><link>https://example.com/q</link>
              <description>&lt;img src="https://cdn.example.com/pic.jpg?width=1&amp;height=2" /&gt;&lt;img src="https://cdn.example.com/big.jpg?width=140" width="700" /&gt;</description>
            </item>
            <item><title>Inline img query param width=1 not mistaken for pixel</title><link>https://example.com/q2</link>
              <description>&lt;img src="https://cdn.example.com/photo.jpg?width=1&amp;height=1" /&gt;</description>
            </item>
            <item><title>Inline img attribute entities decoded once</title><link>https://example.com/q3</link>
              <description><![CDATA[<img src="https://cdn.example.com/x.jpg?token=abc&amp;amp;size=large" />]]></description>
            </item>
            <item><title>Double-escaped inline img still extracted</title><link>https://example.com/q4</link>
              <description>&amp;lt;img src="https://cdn.example.com/double.jpg" width="640" /&amp;gt;</description>
            </item>
            </channel></rss>""")
        self.assertEqual(
            [item.get("image") for item in items],
            [
                "https://cdn.example.com/unicode-w.jpg",
                "https://cdn.example.com/good-atom.jpg",
                "https://cdn.example.com/big.jpg?width=140",
                "https://cdn.example.com/photo.jpg?width=1&height=1",
                "https://cdn.example.com/x.jpg?token=abc&amp;size=large",
                "https://cdn.example.com/double.jpg",
            ],
        )

    def test_hn_date_is_submission_not_publication(self):
        payload = {
            "hits": [
                {
                    "title": "AI headline",
                    "url": "https://example.com/a",
                    "created_at_i": 1791460800,
                }
            ]
        }
        seen_urls = []

        def fake_fetch(url, *args):
            seen_urls.append(url)
            return json.dumps(payload).encode()

        items = news.fetch_hn(DAY, DAY, 1, fetch=fake_fetch)
        self.assertEqual(items[0]["date_basis"], "submitted")
        self.assertIn("points%3E%3D50", seen_urls[0])

    def test_gdelt_date_is_first_seen(self):
        payload = {
            "articles": [
                {
                    "title": "AI headline",
                    "url": "https://example.com/a",
                    "seendate": "20261008T120000Z",
                }
            ]
        }
        items = news.fetch_gdelt(
            "AI", DAY, DAY, 1, fetch=lambda *args: json.dumps(payload).encode()
        )
        self.assertEqual(items[0]["date_basis"], "first_seen")


class StoryTests(unittest.TestCase):
    def test_exact_url_grouped_despite_title_difference(self):
        stories = news.group_stories(
            [article(), article("A completely different headline")]
        )
        self.assertEqual(len(stories), 1)
        self.assertEqual(stories[0]["outlets"], 1)

    def test_publisher_not_retrieval_path_count(self):
        a, b = article(), article(url="https://example.com/other")
        b["source"] = "Hacker News"
        self.assertEqual(news.group_stories([a, b])[0]["outlets"], 1)

    def test_two_domains_counted(self):
        stories = news.group_stories(
            [article(), article(url="https://other.com/story")]
        )
        self.assertEqual(stories[0]["outlets"], 2)

    def test_numbers_and_negation_do_not_merge(self):
        a = article("AI company releases language model version 3")
        b = article("AI company releases language model version 4", "https://b.com/a")
        c = article(
            "AI company never releases language model version 3", "https://c.com/a"
        )
        self.assertEqual(len(news.group_stories([a, b, c])), 3)

    def test_chinese_headlines_group_by_character_pairs(self):
        same = [
            article("国务院发布新一轮稳增长政策措施", "https://a.example/1", "major"),
            article(
                "国务院发布新一轮稳增长政策措施 涉及消费",
                "https://b.example/2",
                "major",
            ),
        ]
        self.assertEqual(len(news.group_stories(same)), 1)
        different = [
            same[0],
            article("台风登陆广东沿海地区", "https://c.example/3", "major"),
        ]
        self.assertEqual(len(news.group_stories(different)), 2)

    def test_no_transitive_merge(self):
        # a matches b (5/7 overlap, 5/9 jaccard) and b matches c (5/7 overlap, 5/10 jaccard),
        # while a does not match c directly (3/7 overlap < 0.5, 3/12 jaccard < 0.35).
        a = article("alpha beta gamma delta epsilon zeta omega", "https://a.com/a")
        b = article("alpha beta gamma delta epsilon eta theta", "https://b.com/a")
        c = article("alpha beta gamma eta theta iota kappa lambda", "https://c.com/a")
        self.assertEqual(len(news.group_stories([a, b, c])), 2)

    def test_cross_outlet_breaking_event_clustering(self):
        items = [
            article(
                "Russia-Ukraine brief ceasefire takes effect after prisoner swap",
                "https://aljazeera.com/1",
                "major",
            ),
            article(
                "Second 48-hour ceasefire between Ukraine and Russia takes effect",
                "https://bbc.co.uk/2",
                "major",
            ),
            article(
                "Ukraine hit by huge missile and drone attack shortly before start of ceasefire",
                "https://theguardian.com/3",
                "major",
            ),
        ]
        grouped = news.group_stories(items)
        self.assertEqual(len(grouped), 2)
        self.assertEqual(sorted(g["outlets"] for g in grouped), [1, 2])

    def test_clustering_rejects_contradictory_and_swapped_short_headlines(self):
        self.assertEqual(
            len(
                news.group_stories(
                    [
                        article(
                            "Trump says Iran talks fail", "https://a.com/1", "major"
                        ),
                        article(
                            "Trump says Iran talks succeed", "https://b.com/2", "major"
                        ),
                    ]
                )
            ),
            2,
        )
        self.assertEqual(
            len(
                news.group_stories(
                    [
                        article(
                            "Police arrest man after London attack",
                            "https://a.com/3",
                            "national",
                        ),
                        article(
                            "Police arrest woman after London attack",
                            "https://b.com/4",
                            "national",
                        ),
                    ]
                )
            ),
            2,
        )

    def test_news_views_more_per_section_and_requested_sections(self):
        from goodmorning.news.news_views import MORE_PER_SECTION, by_section

        self.assertEqual(MORE_PER_SECTION, 10)
        stories = [
            {
                "section": "national",
                "title": f"Story {i}",
                "links": [{"source": "NPR", "url": f"https://npr.org/{i}"}],
                "outlets": 1,
                "ranking": {"score": 8, "eligible": True, "genre": "news"},
            }
            for i in range(15)
        ]
        payload = {
            "stories": stories[:4],
            "candidates": stories,
            "sections_requested": ["national"],
        }
        sections = by_section(payload)
        self.assertEqual(list(sections.keys()), ["national"])
        self.assertEqual(len(sections["national"]["selected"]), 4)
        self.assertEqual(len(sections["national"]["more"]), 10)
        self.assertEqual(sections["national"]["candidates_total"], 15)

    def test_dates_and_sections_separate(self):
        a, b, c = article(), article(section="major"), article()
        c["date"] = "2026-10-07"
        self.assertEqual(len(news.group_stories([a, b, c])), 3)

    def test_per_day_section_limits_and_diversity(self):
        stories = [
            news.group_stories(
                [
                    article(
                        f"OpenAI releases reasoning model {i}"
                        if section == "ai"
                        else f"Government approves national budget legislation {i}",
                        f"https://site{i}.com/a",
                        section,
                    )
                ]
            )[0]
            for section in ("ai", "major", "national")
            for i in range(5)
        ]
        result = news.select_stories(stories, 2)
        self.assertEqual(len(result), 6)
        self.assertEqual(
            news.coverage_for(result, DAY, DAY, "US")[DAY.isoformat()],
            {"ai": 2, "major": 2, "national": 2},
        )

    def test_compact_links_and_markdown_escape(self):
        story = news.group_stories([article("AI [click](evil) model")])[0]
        compact = news.compact_story(story, 1)
        self.assertNotIn("sources", compact)
        self.assertEqual(len(compact["links"]), 1)
        self.assertEqual(compact["outlets"], 1)
        self.assertIn(r"\[click\]", news.story_line_md(story))

    def test_nonpublication_dates_are_labeled(self):
        item = article()
        item["date_basis"] = "first_seen"
        story = news.group_stories([item])[0]
        self.assertEqual(news.compact_story(story, 1)["date_basis"], "first_seen")
        self.assertNotIn(
            "date_basis", news.compact_story(news.group_stories([article()])[0], 1)
        )


class CacheTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.cache = NewsCache(self.directory.name)
        self.now = 1000000
        self.calls = []

    def tearDown(self):
        self.cache.close()
        self.directory.cleanup()

    def fetcher(self, response=None, **kwargs):
        def opener(request, **options):
            self.calls.append(request)
            if isinstance(response, Exception):
                raise response
            return response or Response(headers={"ETag": '"version1"'})

        return Fetcher(self.cache, opener=opener, clock=lambda: self.now, **kwargs)

    def test_repeat_run_no_network(self):
        self.assertEqual(self.fetcher().get("https://example.com/feed"), b"data")
        self.assertEqual(self.fetcher().get("https://example.com/feed"), b"data")
        self.assertEqual(len(self.calls), 1)

    def test_refresh_and_future_clock_entry(self):
        url = "https://example.com/feed"
        self.fetcher().get(url)
        self.fetcher(refresh=True).get(url)
        self.now -= 10
        self.fetcher().get(url)
        self.assertEqual(len(self.calls), 3)

    def test_secret_header_not_cached(self):
        url = "https://newsapi.org/feed"
        self.fetcher().get(url, headers={"X-Api-Key": "test-secret"})
        self.assertEqual(self.calls[0].get_header("X-api-key"), "test-secret")
        dump = "\n".join(self.cache.db.iterdump())
        self.assertNotIn("test-secret", dump)

    def test_conditional_304(self):
        url = "https://example.com/feed"
        self.fetcher().get(url)
        self.now += 3601
        f = self.fetcher(urllib.error.HTTPError(url, 304, "unchanged", {}, None))
        self.assertEqual(f.get(url), b"data")
        self.assertEqual(self.calls[-1].get_header("If-none-match"), '"version1"')
        self.assertEqual(f.stats["revalidated"], 1)

    def test_429_cooldown_persists_across_fetchers_and_urls(self):
        url = "https://example.com/feed"
        f = self.fetcher(
            urllib.error.HTTPError(url, 429, "slow", {"Retry-After": "120"}, None)
        )
        with self.assertRaises(OSError):
            f.get(url)
        with self.assertRaises(OSError):
            self.fetcher().get("https://example.com/another")
        self.assertEqual(len(self.calls), 1)
        self.now += 121
        self.fetcher().get(url)
        self.assertEqual(len(self.calls), 2)

    def test_retry_after_http_date(self):
        url = "https://example.com/feed"
        retry = news.email.utils.format_datetime(
            dt.datetime.fromtimestamp(self.now + 120, UTC)
        )
        f = self.fetcher(
            urllib.error.HTTPError(url, 429, "slow", {"Retry-After": retry}, None)
        )
        with self.assertRaises(OSError):
            f.get(url)
        until = self.cache.db.execute("SELECT until FROM cooldowns").fetchone()[0]
        self.assertEqual(until, self.now + 120)

    def test_stale_fallback_is_disclosed_and_expires(self):
        url = "https://example.com/feed"
        self.fetcher().get(url)
        self.now += 4000
        f = self.fetcher(OSError("sensitive URL and provider text"))
        self.assertEqual(f.get(url), b"data")
        self.assertEqual(f.stats["stale"], 1)
        self.assertNotIn("sensitive", f.warnings[0])
        self.now += 86400
        with self.assertRaises(OSError):
            f.get(url)

    def test_truncated_response_uses_disclosed_stale_copy(self):
        url = "https://example.com/feed"
        self.fetcher().get(url)
        self.now += 4000
        f = self.fetcher(http.client.IncompleteRead(b"partial"))
        self.assertEqual(f.get(url), b"data")
        self.assertEqual(f.stats["stale"], 1)

    def test_feed_images_are_read_from_the_archive_without_creating_one(self):
        self.cache.archive(
            [
                {
                    **article(url="https://example.com/a"),
                    "image": "https://img.example.com/a.jpg",
                },
                article(url="https://example.com/b"),
            ],
            "rss:world",
        )
        self.assertEqual(
            feed_images(
                self.directory.name, ["https://example.com/a", "https://example.com/b"]
            ),
            {"https://example.com/a": "https://img.example.com/a.jpg"},
        )
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as empty:
            self.assertEqual(feed_images(empty, ["https://example.com/a"]), {})
            self.assertEqual(list(Path(empty).iterdir()), [])

    def test_feed_images_normalizes_canonical_urls_and_keys_by_requested_url(self):
        self.cache.archive(
            [
                {
                    **article(
                        url="https://www.TheGuardian.com/world/story?utm_source=rss&id=1"
                    ),
                    "image": "https://i.guim.co.uk/story-700.jpg",
                },
                {
                    **article(url="https://example.com/clean"),
                    "image": "https://cdn.example.com/clean.jpg",
                },
            ],
            "rss:world",
        )
        req_guardian = "https://www.theguardian.com/world/story?id=1&utm_medium=share"
        req_clean = "https://EXAMPLE.COM/clean?fbclid=abc"
        self.assertEqual(
            feed_images(self.directory.name, [req_guardian, req_clean]),
            {
                req_guardian: "https://i.guim.co.uk/story-700.jpg",
                req_clean: "https://cdn.example.com/clean.jpg",
            },
        )
        # An imageless HN entry for the same canonical URL must not hide the RSS image row.
        self.cache.archive(
            [
                {
                    **article(
                        url="https://www.TheGuardian.com/world/story?utm_source=hn&id=1",
                    ),
                    "published": "2026-10-08T23:59:00+00:00",
                }
            ],
            "hn",
        )
        self.assertEqual(
            feed_images(self.directory.name, [req_guardian]),
            {req_guardian: "https://i.guim.co.uk/story-700.jpg"},
        )

    def test_offline_never_calls_opener(self):
        f = self.fetcher(offline=True)
        with self.assertRaises(OSError):
            f.get("https://example.com/uncached")
        self.assertEqual(self.calls, [])

    def test_response_size_bounded(self):
        with self.assertRaises(OSError):
            self.fetcher(Response(b"x" * (MAX_BYTES + 1))).get(
                "https://example.com/feed"
            )

    def test_archive_survives_feed_rollover_and_provider_scopes(self):
        self.cache.archive([article()], "rss:world")
        self.cache.archive([article("Different", "https://hn.com/a")], "hn")
        start, end = (
            dt.datetime(2026, 10, 8, tzinfo=UTC),
            dt.datetime(2026, 10, 9, tzinfo=UTC),
        )
        self.assertEqual(len(self.cache.articles(start, end, ["rss:world"])), 1)
        self.assertEqual(len(self.cache.articles(start, end, ["rss:world", "hn"])), 2)
        self.assertEqual(len(self.cache.articles(start, end, ["rss:US"])), 0)

    def test_no_cache_creates_no_files(self):
        path = Path(self.directory.name) / "unused"
        cache = NewsCache(str(path), enabled=False)
        cache.archive([article()])
        cache.close()
        self.assertFalse(path.exists())


class CLITests(unittest.TestCase):
    def test_changed_national_feeds_cannot_reuse_legacy_country_archive(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            now = dt.datetime.now(UTC)
            day = now.date()
            cached = article("Old outlet story", section="national")
            cached.update(published=now.isoformat(), date=day.isoformat())
            cache = NewsCache(directory)
            cache.archive([cached], "rss:CN")
            cache.close()
            args = news.parse_args(
                [
                    "--cache-dir",
                    directory,
                    "--provider",
                    "rss",
                    "--country",
                    "CN",
                    "--timezone",
                    "UTC",
                ]
            )
            cfg = {
                "feeds": [],
                "countries": {
                    "CN": [
                        {
                            "name": "New outlet",
                            "url": "https://new.invalid/feed",
                            "section": "national",
                        }
                    ]
                },
            }
            with patch.object(news, "fetch_rss", side_effect=OSError("unavailable")):
                result = news.collect(args, day, day, UTC, cfg, "CN", day)
            self.assertEqual(result["coverage"][day.isoformat()]["national"], 0)

    def invoke(self, args, feeds=None):
        stdout, stderr = io.StringIO(), io.StringIO()
        cfg = {
            "feeds": feeds or [],
            "countries": {
                "US": [
                    {
                        "name": "US Feed",
                        "url": "https://us.com/feed",
                        "section": "national",
                    }
                ]
            },
        }
        with (
            tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory,
            contextlib.redirect_stdout(stdout),
            contextlib.redirect_stderr(stderr),
            patch.object(news, "load_sources", return_value=cfg),
        ):
            # Pin --today: the CLI drops items older than 34 days before today, so a real clock ages DAY out.
            code = news.main(
                [
                    "--since",
                    DAY.isoformat(),
                    "--today",
                    DAY.isoformat(),
                    "--cache-dir",
                    directory,
                    *args,
                ]
            )
        return code, stdout.getvalue(), stderr.getvalue()

    def test_validation_before_network(self):
        for args in (
            ["--since", "2026-10-01", "--until", "2026-10-08"],
            ["--timeout", "0"],
            ["--timezone", "Invalid/Zone"],
            ["--offline", "--refresh"],
            ["--country", "XX"],
        ):
            with (
                self.subTest(args=args),
                patch.object(Fetcher, "get", side_effect=AssertionError("network")),
            ):
                with self.assertRaises(SystemExit):
                    self.invoke(args)

    def test_failure_output_does_not_leak_provider_text(self):
        with patch.object(news, "fetch_hn", side_effect=OSError("SECRET")):
            code, output, _ = self.invoke(["--provider", "hn", "--format", "json"])
        self.assertEqual(code, 1)
        self.assertNotIn("SECRET", output)
        self.assertEqual(json.loads(output)["coverage"][DAY.isoformat()]["ai"], 0)

    def test_sections_flag_restricts_feeds_and_output(self):
        called = []

        def rss(url, *args):
            called.append(url)
            return [
                {
                    "title": "Government approves national budget legislation",
                    "url": url.replace("feed", "article"),
                    "published": dt.datetime(2026, 10, 8, 12, tzinfo=UTC),
                }
            ]

        feeds = [
            {"name": "World", "url": "https://world.com/feed", "section": "major"},
            {"name": "AI Feed", "url": "https://ai.com/feed", "section": "ai"},
        ]
        with (
            patch.object(news, "fetch_rss", side_effect=rss),
            patch.object(
                news, "fetch_hn", side_effect=AssertionError("should skip hn")
            ),
        ):
            code, output, _ = self.invoke(
                [
                    "--country",
                    "US",
                    "--sections",
                    "national",
                    "--format",
                    "json",
                ],
                feeds,
            )
        self.assertEqual(code, 0)
        data = json.loads(output)
        self.assertEqual(called, ["https://us.com/feed"])
        self.assertEqual(data["sections_requested"], ["national"])
        self.assertEqual(list(data["coverage"][DAY.isoformat()].keys()), ["national"])
        self.assertEqual({s["section"] for s in data["stories"]}, {"national"})

    def test_exclude_urls_file_filters_before_selection(self):
        def rss(url, *args):
            return [
                {
                    "title": f"Government approves national budget legislation {i}",
                    "url": f"https://world.com/story-{i}",
                    "published": dt.datetime(2026, 10, 8, 12 + i, tzinfo=UTC),
                }
                for i in range(5)
            ]

        feeds = [{"name": "World", "url": "https://world.com/feed", "section": "major"}]
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as extra_dir:
            exclude = Path(extra_dir) / "shown.txt"
            exclude.write_text(
                "https://world.com/story-4?utm_source=rss\n\n# comment\n",
                encoding="utf-8",
            )
            with patch.object(news, "fetch_rss", side_effect=rss):
                code, output, _ = self.invoke(
                    [
                        "--provider",
                        "rss",
                        "--sections",
                        "major",
                        "--exclude-urls-file",
                        str(exclude),
                        "--format",
                        "json",
                    ],
                    feeds,
                )
            self.assertEqual(code, 0)
            urls = {s["links"][0]["url"] for s in json.loads(output)["stories"]}
            self.assertEqual(len(urls), 4)
            self.assertNotIn("https://world.com/story-4", urls)
            self.assertIn("https://world.com/story-0", urls)
            # Missing exclude file is handled safely.
            with patch.object(news, "fetch_rss", side_effect=rss):
                code, _, _ = self.invoke(
                    [
                        "--provider",
                        "rss",
                        "--sections",
                        "major",
                        "--exclude-urls-file",
                        str(Path(extra_dir) / "missing.txt"),
                        "--format",
                        "json",
                    ],
                    feeds,
                )
            self.assertEqual(code, 0)

    def test_exclude_urls_filters_entire_cluster_after_grouping(self):
        def rss(url, *args):
            if "outlet-a" in url:
                return [
                    {
                        "title": "Russia-Ukraine brief ceasefire takes effect after prisoner swap",
                        "url": "https://outlet-a.com/ceasefire",
                        "published": dt.datetime(2026, 10, 8, 12, tzinfo=UTC),
                    }
                ]
            return [
                {
                    "title": "Second 48-hour ceasefire between Ukraine and Russia takes effect",
                    "url": "https://outlet-b.com/ceasefire",
                    "published": dt.datetime(2026, 10, 8, 13, tzinfo=UTC),
                },
                {
                    "title": "Parliament passes national housing reform legislation",
                    "url": "https://outlet-b.com/housing",
                    "published": dt.datetime(2026, 10, 8, 14, tzinfo=UTC),
                },
            ]

        feeds = [
            {
                "name": "Outlet A",
                "url": "https://outlet-a.com/feed",
                "section": "major",
            },
            {
                "name": "Outlet B",
                "url": "https://outlet-b.com/feed",
                "section": "major",
            },
        ]
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as extra_dir:
            exclude = Path(extra_dir) / "shown.txt"
            exclude.write_text("https://outlet-a.com/ceasefire\n", encoding="utf-8")
            with patch.object(news, "fetch_rss", side_effect=rss):
                code, output, _ = self.invoke(
                    [
                        "--provider",
                        "rss",
                        "--sections",
                        "major",
                        "--exclude-urls-file",
                        str(exclude),
                        "--format",
                        "json",
                    ],
                    feeds,
                )
            self.assertEqual(code, 0)
            urls = {s["links"][0]["url"] for s in json.loads(output)["stories"]}
            self.assertEqual(urls, {"https://outlet-b.com/housing"})

    def test_exclude_urls_drops_cluster_when_same_domain_duplicate_was_shown(self):
        # URL1 (later) and URL2 (earlier) belong to the same domain and event.
        # Per-domain dedup keeps URL2, so filtering must check URL1 BEFORE dedup.
        url_shown = "https://bbc.co.uk/news/world-shown"
        url_kept = "https://bbc.co.uk/news/world-kept"
        url_other = "https://reuters.com/world/housing"
        items = [
            {
                **article(
                    "Russia-Ukraine brief ceasefire takes effect after prisoner swap",
                    url_kept,
                    "major",
                ),
                "published": "2026-10-08T10:00:00+00:00",
            },
            {
                **article(
                    "Second 48-hour ceasefire between Ukraine and Russia takes effect",
                    url_shown,
                    "major",
                ),
                "published": "2026-10-08T12:00:00+00:00",
            },
            article(
                "Parliament passes national housing reform legislation",
                url_other,
                "major",
            ),
        ]
        # Without exclusion, per-domain dedup keeps the earlier URL and drops url_shown.
        without = news.group_stories(items)
        self.assertEqual(len(without), 2)
        self.assertTrue(
            any([s["url"] for s in g["sources"]] == [url_kept] for g in without)
        )
        # With url_shown excluded, the entire same-domain cluster must be dropped.
        with_excl = news.group_stories(items, exclude_urls={url_shown})
        self.assertEqual([g["sources"][0]["url"] for g in with_excl], [url_other])

    def test_load_exclude_urls_rejects_symlink_fifo_and_oversized(self):
        import os

        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as extra_dir:
            target = Path(extra_dir) / "real.txt"
            target.write_text("https://example.com/a\n", encoding="utf-8")
            link = Path(extra_dir) / "link.txt"
            link.symlink_to(target)
            with self.assertRaises(ValueError):
                news.load_exclude_urls(str(link))

            oversized = Path(extra_dir) / "big.txt"
            oversized.write_bytes(b"https://example.com/a\n" * 60000)
            with self.assertRaises(ValueError):
                news.load_exclude_urls(str(oversized))

            if hasattr(os, "mkfifo"):
                fifo = Path(extra_dir) / "pipe.txt"
                os.mkfifo(fifo)
                with self.assertRaises(ValueError):
                    news.load_exclude_urls(str(fifo))

    def test_national_and_world_are_separate(self):
        def rss(url, *args):
            return [
                {
                    "title": "Government approves national budget legislation",
                    "url": url.replace("feed", "article"),
                    "published": dt.datetime(2026, 10, 8, 12, tzinfo=UTC),
                }
            ]

        feeds = [{"name": "World", "url": "https://world.com/feed", "section": "major"}]
        with patch.object(news, "fetch_rss", side_effect=rss):
            code, output, _ = self.invoke(
                ["--provider", "rss", "--country", "US", "--format", "json"], feeds
            )
        self.assertEqual(code, 0)
        self.assertEqual(
            {s["section"] for s in json.loads(output)["stories"]}, {"major", "national"}
        )

    def test_sources_run_concurrently(self):
        barrier = threading.Barrier(2)

        def rss(url, *args):
            barrier.wait(timeout=2)
            return [
                {
                    "title": "Government approves national budget legislation",
                    "url": url.replace("feed", "article"),
                    "published": dt.datetime(2026, 10, 8, 12, tzinfo=UTC),
                }
            ]

        feeds = [
            {"name": str(i), "url": f"https://world{i}.com/feed", "section": "major"}
            for i in range(2)
        ]
        with patch.object(news, "fetch_rss", side_effect=rss):
            code, _, _ = self.invoke(["--provider", "rss"], feeds)
        self.assertEqual(code, 0)

    def test_default_does_not_call_gdelt(self):
        item = {
            "title": "OpenAI releases reasoning model",
            "url": "https://example.com/a",
            "published": dt.datetime(2026, 10, 8, 12, tzinfo=UTC),
        }
        with (
            patch.object(news, "fetch_hn", return_value=[item]),
            patch.object(news, "fetch_gdelt") as gdelt,
        ):
            code, _, _ = self.invoke([])
        self.assertEqual(code, 0)
        gdelt.assert_not_called()

    def test_offline_reads_archive_without_source_calls(self):
        yesterday = dt.datetime.now(UTC).date() - dt.timedelta(days=1)
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            cache = NewsCache(directory)
            item = article()
            item["published"] = f"{yesterday}T12:00:00+00:00"
            cache.archive([item], "hn")
            cache.close()
            stdout = io.StringIO()
            with (
                contextlib.redirect_stdout(stdout),
                patch.object(news, "fetch_hn", side_effect=AssertionError),
            ):
                code = news.main(
                    [
                        "--since",
                        yesterday.isoformat(),
                        "--cache-dir",
                        directory,
                        "--offline",
                        "--provider",
                        "hn",
                        "--format",
                        "json",
                    ]
                )
            self.assertEqual(code, 0)
            self.assertEqual(json.loads(stdout.getvalue())["fetch"]["requests"], 0)

    def test_corrupt_cache_is_not_deleted(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            path = Path(directory) / "news.sqlite"
            path.write_bytes(b"existing unrelated contents")
            with self.assertRaises(SystemExit) as stopped:
                news.main(["--cache-dir", directory])
            self.assertNotIn(stopped.exception.code, (0, None))
            self.assertEqual(path.read_bytes(), b"existing unrelated contents")

    def test_http_get_caps_response_size_and_feed_images_chunks_large_queries(self):
        from goodmorning.news.news_cache import MAX_BYTES, feed_images

        class OversizedResponse:
            def read(self, n=-1):
                return b"x" * (MAX_BYTES + 1 if n < 0 else min(n, MAX_BYTES + 1))

            def __enter__(self):
                return self

            def __exit__(self, *args):
                return False

        with (
            patch.object(
                news.urllib.request, "urlopen", return_value=OversizedResponse()
            ),
            self.assertRaises(ValueError),
        ):
            news.http_get("https://example.com/feed.xml", timeout=5)

        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            cache = NewsCache(directory)
            item = article(url="https://example.com/item-1050")
            item["image"] = "https://cdn.example.com/img.jpg"
            cache.archive([item], "rss")
            cache.close()
            urls = [f"https://example.com/item-{i}" for i in range(1200)]
            self.assertEqual(
                feed_images(directory, urls),
                {"https://example.com/item-1050": "https://cdn.example.com/img.jpg"},
            )

    def test_news_cache_survives_locked_wal_pragma_and_concurrent_opens(self):
        import sqlite3
        from concurrent.futures import ThreadPoolExecutor

        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            # First verify concurrent initialization does not raise database is locked.
            def open_close(_):
                cache = NewsCache(directory)
                cache.close()
                return True

            with ThreadPoolExecutor(max_workers=8) as pool:
                self.assertEqual(list(pool.map(open_close, range(16))), [True] * 16)

        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            # Verify OperationalError specifically on PRAGMA journal_mode=WAL falls back cleanly.
            real_connect = sqlite3.connect

            class WalLockedConnection:
                def __init__(self, inner):
                    self._inner = inner

                def execute(self, sql, *args, **kwargs):
                    if "journal_mode=WAL" in sql:
                        raise sqlite3.OperationalError("database is locked")
                    return self._inner.execute(sql, *args, **kwargs)

                def __getattr__(self, name):
                    return getattr(self._inner, name)

                def __enter__(self):
                    return self._inner.__enter__()

                def __exit__(self, *args):
                    return self._inner.__exit__(*args)

            with patch(
                "goodmorning.news.news_cache.sqlite3.connect",
                side_effect=lambda *a, **kw: WalLockedConnection(
                    real_connect(*a, **kw)
                ),
            ):
                cache = NewsCache(directory)
                cache.archive([article(url="https://example.com/wal-fallback")], "rss")
                cache.close()


if __name__ == "__main__":
    unittest.main()
