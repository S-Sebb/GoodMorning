"""Unit tests for the Life local news category across sourcing, ranking, CLI, jobs, and UI."""

import datetime as dt
import hashlib
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from support import TEMP_ROOT

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))

from goodmorning.briefings import briefing_document as native
from goodmorning.briefings import briefing_guides
from goodmorning.briefings import briefing_job as job_mod
from goodmorning.briefings import briefing_layout as layout
from goodmorning.news import news, news_life
from goodmorning.news.news_rank import POLICY, importance
from goodmorning.news.news_views import report_view
from goodmorning.web import ui_json

DAY = dt.date(2026, 10, 8)
UTC = dt.UTC


def life_item(title, hour=12, **extra):
    return {
        "title": title,
        "section": "life",
        "date": str(DAY),
        "published": f"{DAY}T{hour:02d}:00:00+00:00",
        "source": "Local Outlet",
        "url": "https://example.invalid/"
        + hashlib.sha256(title.encode()).hexdigest()[:16],
        "lean": "unrated",
        **extra,
    }


class NewsLifeSourcingTests(unittest.TestCase):
    def test_decode_redirect_url_unwraps_bing_and_rejects_opaque_or_private(self):
        wrapped = (
            "http://www.bing.com/news/apiclick.aspx?ref=FexRss&aid=&tid=abc"
            "&url=https%3a%2f%2fwww.bbc.co.uk%2fnews%2farticles%2fcq4ggemnm38no%3fat_medium%3dRSS%26utm_source%3dbing"
        )
        self.assertEqual(
            news_life.decode_redirect_url(wrapped),
            "https://www.bbc.co.uk/news/articles/cq4ggemnm38no",
        )
        # Opaque Google News wrapper is rejected rather than left opaque.
        self.assertEqual(
            news_life.decode_redirect_url(
                "https://news.google.com/rss/articles/CBMi123456"
            ),
            "",
        )
        # Private / loopback / credential / non-http targets are rejected.
        for bad in (
            "http://www.bing.com/news/apiclick.aspx?url=http%3A%2F%2F127.0.0.1%2Fsecret",
            "http://www.bing.com/news/apiclick.aspx?url=http%3A%2F%2F169.254.169.254%2Flatest",
            "http://www.bing.com/news/apiclick.aspx?url=file%3A%2F%2F%2Fetc%2Fpasswd",
            "https://user:pass@example.org/story",
            "http://localhost/admin",
        ):
            with self.subTest(bad=bad):
                self.assertEqual(news_life.decode_redirect_url(bad), "")

    def test_resolve_location_caches_geocode_and_falls_back_gracefully_on_error(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as tmp:
            calls = []

            def fake_geo(city, timeout=8):
                calls.append(city)
                return {
                    "latitude": 51.5085,
                    "longitude": -0.1257,
                    "city": "London",
                    "country": "GB",
                    "admin1": "England",
                }

            first = news_life.resolve_location(
                "London, England, GB",
                "global",
                cache_dir=tmp,
                geocode_fn=fake_geo,
            )
            second = news_life.resolve_location(
                "London, England, GB",
                "global",
                cache_dir=tmp,
                geocode_fn=fake_geo,
            )
            self.assertEqual(first["city"], "London")
            self.assertEqual(first["country"], "GB")
            self.assertEqual(first["admin1"], "England")
            self.assertFalse(first["is_china"])
            self.assertEqual(first, second)
            self.assertEqual(len(calls), 1)

            # Geocoder failure never raises and cleanly falls back to parsed raw city.
            fallback = news_life.resolve_location(
                "Seattle, Washington, US",
                "global",
                cache_dir=tmp,
                geocode_fn=lambda *a, **kw: (_ for _ in ()).throw(RuntimeError("down")),
            )
            self.assertEqual(fallback["city"], "Seattle")
            self.assertEqual(fallback["admin1"], "Washington")
            self.assertEqual(fallback["country"], "US")

    def test_resolve_location_mainland_china_uses_zh_name_and_feeds_omit_mkt_zh_cn(
        self,
    ):
        loc = news_life.resolve_location(
            "Shanghai, Shanghai, CN",
            "mainland-china",
            offline=True,
        )
        self.assertTrue(loc["is_china"])
        self.assertEqual(loc["zh_city"], "上海")
        feeds = news_life.build_life_feeds(loc)
        self.assertGreaterEqual(len(feeds), 3)
        for feed in feeds:
            self.assertEqual(feed["section"], "life")
            self.assertTrue(feed["url"].startswith("https://"))
            self.assertNotIn("mkt=zh-CN", feed["url"])
            self.assertNotIn("cc=CN", feed["url"])
            self.assertIn("%E4%B8%8A%E6%B5%B7", feed["url"])

    def test_build_life_feeds_includes_curated_regional_and_bing_for_uk_and_ca(self):
        london = news_life.resolve_location(
            "London, England, GB", "global", offline=True
        )
        feeds = news_life.build_life_feeds(london)
        names = [f["name"] for f in feeds]
        self.assertIn("BBC London", names)
        self.assertTrue(any(f["is_bing"] for f in feeds))

        toronto = news_life.resolve_location(
            "Toronto, Ontario, CA", "global", offline=True
        )
        self.assertIn(
            "CBC Toronto", [f["name"] for f in news_life.build_life_feeds(toronto)]
        )

        small_scot = news_life.resolve_location(
            "Kirkwall, Scotland, GB", "global", offline=True
        )
        scot_feeds = news_life.build_life_feeds(small_scot)
        bbc_scot = next(f for f in scot_feeds if f["name"] == "BBC Scotland")
        # Nation-level fallback requires city mention so small towns stay quiet.
        self.assertTrue(bbc_scot["location_terms"])

    def test_fetch_life_rss_decodes_bing_filters_relevance_and_rejects_unsafe_xml(self):
        xml = b"""<?xml version="1.0" encoding="utf-8"?>
        <rss version="2.0" xmlns:News="http://www.bing.com:80/news/search">
          <channel>
            <item>
              <title>Weekend closures to affect London Overground line</title>
              <link>http://www.bing.com/news/apiclick.aspx?ref=FexRss&amp;url=https%3a%2f%2fwww.standard.co.uk%2fnews%2flondon-closure</link>
              <description>Transport for London announced weekend line closures.</description>
              <pubDate>Thu, 08 Oct 2026 10:00:00 GMT</pubDate>
              <News:Source>Evening Standard</News:Source>
              <News:Image>https://img.example.org/tube.jpg</News:Image>
            </item>
            <item>
              <title>10-Day Weather Forecast - London, OH</title>
              <link>http://www.bing.com/news/apiclick.aspx?url=https%3a%2f%2fwww.weatherbug.com%2flondon-oh</link>
              <description>Weather in London, OH.</description>
              <pubDate>Thu, 08 Oct 2026 10:00:00 GMT</pubDate>
              <News:Source>WeatherBug</News:Source>
            </item>
            <item>
              <title>Unrelated satellite launches into orbit</title>
              <link>http://www.bing.com/news/apiclick.aspx?url=https%3a%2f%2fexample.org%2fsatellite</link>
              <description>Space news with no city mention.</description>
              <pubDate>Thu, 08 Oct 2026 10:00:00 GMT</pubDate>
              <News:Source>Space News</News:Source>
            </item>
          </channel>
        </rss>"""
        loc = news_life.resolve_location("London, England, GB", "global", offline=True)
        items = news_life.fetch_life_rss(
            "https://www.bing.com/news/search?q=London&format=rss",
            8,
            lambda url, timeout: xml,
            is_bing=True,
            location_terms=news_life.location_terms(loc),
            wrong_place_re=news_life._wrong_place_pattern(loc),
        )
        self.assertEqual(len(items), 1)
        self.assertEqual(
            items[0]["url"], "https://www.standard.co.uk/news/london-closure"
        )
        self.assertEqual(items[0]["publisher"], "Evening Standard")
        self.assertEqual(items[0]["image"], "https://img.example.org/tube.jpg")

        # Unsafe DOCTYPE / ENTITY XML is rejected.
        xxe = b'<?xml version="1.0"?><!DOCTYPE foo [<!ENTITY xxe "bad">]><rss><channel/></rss>'
        with self.assertRaises(ValueError):
            news_life.fetch_life_rss(
                "https://www.bing.com/news/search?q=London&format=rss",
                8,
                lambda url, timeout: xxe,
            )
        # Non-HTTPS feed URL is rejected.
        with self.assertRaises(ValueError):
            news_life.fetch_life_rss(
                "http://feeds.bbci.co.uk/news/england/london/rss.xml",
                8,
                lambda url, timeout: xml,
            )


class NewsLifeRankingAndQuietDayTests(unittest.TestCase):
    def test_life_ranking_accepts_resident_impact_and_rejects_noise(self):
        good_titles = [
            "New Year's Eve road and station closures in London",
            "Met Office issues severe snow and ice warning for London",
            "Power outage leaves 12,000 Seattle homes without electricity",
            "上海地铁发布重要运营信息：今晚部分站点封站跳停",
            "上海发布重要天气提示！寒潮来袭气温骤降",
            "Borough council approves rent and energy bill support scheme",
        ]
        for title in good_titles:
            with self.subTest(good=title):
                ranked = importance(news.group_stories([life_item(title)])[0])
                self.assertTrue(ranked["eligible"], ranked)
                self.assertIn("local_resident_impact", ranked["reasons"])

        noise_titles = [
            "London stars recognised in New Year Honours list",
            "London's Cubans fear for families after US strikes",
            "Seattle Seahawks add receiver to practice squad",
            "Man in court over murder of his mother in Dulwich",
            "Orange cat surprises gray tabby in Shanghai",
            "明星演唱会门票秒空引发热议",
            "Seven West End theatre shows closing next month",
            "A quiet afternoon photo walk through the old town",
        ]
        for title in noise_titles:
            with self.subTest(noise=title):
                ranked = importance(news.group_stories([life_item(title)])[0])
                self.assertFalse(ranked["eligible"], ranked)

    def test_select_stories_excludes_life_from_quiet_day_floor_and_deduplicates(self):
        # Quiet day: ineligible positive-priority life items must NEVER be backfilled.
        quiet_life = [
            life_item("Community museum marks anniversary", hour=12, priority=2),
            life_item("Local park celebrates spring flowers", hour=11, priority=2),
        ]
        self.assertEqual(news.select_stories(news.group_stories(quiet_life), 4), [])

        # Deduplication: a story already selected in national/major is omitted from life.
        shared_url = "https://www.bbc.co.uk/news/articles/c12345"
        national_story = {
            "title": "Government announces national NHS budget legislation",
            "section": "national",
            "date": str(DAY),
            "published": f"{DAY}T10:00:00+00:00",
            "source": "BBC UK",
            "url": shared_url + "?at_medium=RSS&at_campaign=rss",
            "lean": "center",
        }
        dup_life = life_item(
            "Government announces national NHS budget legislation",
            hour=10,
            url=shared_url,
        )
        unique_life = life_item(
            "Weekend closures to affect London Overground line",
            hour=11,
            url="https://www.standard.co.uk/news/overground-closures",
        )
        selected = news.select_stories(
            news.group_stories([national_story, dup_life, unique_life]), 4
        )
        life_selected = [s for s in selected if s["section"] == "life"]
        self.assertEqual([s["title"] for s in life_selected], [unique_life["title"]])

    def test_collect_and_report_view_with_city_and_quiet_day(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as tmp:
            cfg = {
                "feeds": [
                    {
                        "name": "BBC World",
                        "url": "https://feeds.bbci.co.uk/news/world/rss.xml",
                        "section": "major",
                    }
                ],
                "countries": {},
                "ranking_policy": POLICY,
                "editorial_review": True,
            }
            world_raw = [
                {
                    "title": "Government signs ceasefire after missile attacks",
                    "url": "https://example.org/world-1",
                    "published": dt.datetime(2026, 10, 8, 12, tzinfo=UTC),
                }
            ]
            # Quiet small town: 0 eligible life stories.
            args = news.parse_args(
                [
                    "--provider",
                    "rss",
                    "--cache-dir",
                    tmp,
                    "--city",
                    "Hallstatt, Upper Austria, AT",
                    "--region",
                    "global",
                    "--format",
                    "json",
                ]
            )
            fake_feeds = [
                {
                    "name": "Bing Life (Hallstatt weather)",
                    "url": "https://www.bing.com/news/search?q=Hallstatt&format=rss",
                    "section": "life",
                    "lean": "unrated",
                    "role": "journalism",
                    "priority": 0,
                    "is_bing": True,
                    "location_terms": ("Hallstatt",),
                    "wrong_place_re": None,
                }
            ]
            with (
                patch.object(news, "fetch_rss", return_value=world_raw),
                patch.object(
                    news_life,
                    "resolve_location",
                    return_value={
                        "raw": "Hallstatt, Upper Austria, AT",
                        "city": "Hallstatt",
                        "zh_city": "",
                        "admin1": "Upper Austria",
                        "country": "AT",
                        "region": "global",
                        "is_china": False,
                    },
                ),
                patch.object(news_life, "build_life_feeds", return_value=fake_feeds),
                patch.object(news_life, "fetch_life_rss", return_value=[]),
            ):
                result = news.collect(
                    args, DAY, DAY, UTC, cfg, None, DAY + dt.timedelta(days=1)
                )
            self.assertEqual(result["city"], "Hallstatt, Upper Austria, AT")
            self.assertEqual(result["coverage"][str(DAY)]["life"], 0)
            view_payload = {
                **result,
                "stories": [news.compact_story(s, 1) for s in result["stories"]],
            }
            sections = report_view(view_payload, "sections")["sections"]
            self.assertIn("life", sections)
            self.assertEqual(sections["life"]["selected"], [])
            # Without --city, "life" is omitted from sections view.
            no_city_view = report_view(
                {k: v for k, v in view_payload.items() if k != "city"}, "sections"
            )["sections"]
            self.assertNotIn("life", no_city_view)

            # --sections supports "life" explicitly.
            self.assertEqual(news.parse_sections("life"), ("life",))
            self.assertEqual(news.parse_sections("major,life"), ("major", "life"))


class BriefingJobAndUiLifeTests(unittest.TestCase):
    def test_briefing_layout_category_icon_and_ui_json_kind(self):
        pin = layout.icon("pin")
        globe = layout.icon("globe")
        for label in (
            "Life",
            "Life · London",
            "Life - Seattle",
            "本地生活",
            "本地生活 · 上海",
        ):
            with self.subTest(label=label):
                self.assertEqual(layout.category_icon(label), pin)
                self.assertTrue(layout.is_life_category(label))
        # Lifestyle must NOT false-match Life.
        self.assertFalse(layout.is_life_category("Lifestyle"))
        self.assertEqual(layout.category_icon("Lifestyle"), globe)

        story = [["Headline", "Summary.", [["BBC", "https://example.org/s"]]]]
        self.assertEqual(
            ui_json._news_block(["news", "Life · London", story], {})["kind"], "life"
        )
        self.assertEqual(
            ui_json._news_block(["news", "本地生活 · 上海", story], {})["kind"], "life"
        )
        self.assertEqual(ui_json._news_block(["news", "AI", story], {})["kind"], "ai")
        self.assertEqual(
            ui_json._news_block(["news", "World", story], {})["kind"], "world"
        )
        self.assertEqual(
            ui_json._news_block(["news", "UK", story, "GB"], {})["kind"], "national"
        )
        self.assertEqual(
            ui_json._news_block(["news", "Lifestyle", story], {})["kind"], "world"
        )
        # Document validation accepts 3-element Life news blocks unchanged.
        native.block(["news", "Life · London", story], "news")
        native.block(["news", "本地生活 · 上海", story], "news")

    def test_briefing_job_next_step_and_news_gaps_for_life(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as tmp:
            runtime = Path(tmp)
            (runtime / "browser-jobs").mkdir()
            (runtime / "daily").mkdir()
            identifier = "a" * 32
            context = {
                "workflow": "gm",
                "date": "2026-10-10",
                "timezone": "Europe/London",
                "city": "London, England, GB",
                "region": "global",
                "website_language": "en",
                "document_version": 2,
                "paths": {"cache": str(runtime / "cache")},
                "news": {
                    "countries": ["GB", "CN"],
                    "as_of": "2026-10-10T07:00:00+01:00",
                },
            }
            checkpoint = {
                "plan": [["weather", "Weather"], ["news", "News — as of 07:00"]],
                "outcomes": ["ready"],
                "document": {
                    "v": 2,
                    "greeting": "",
                    "opening": "",
                    "sections": [],
                    "lang": "en",
                },
            }
            step = job_mod.next_step(runtime, identifier, "ses_1", context, checkpoint)
            self.assertEqual(len(step["read"]), 2)
            # --city and --region only on first news read command.
            self.assertIn("--city 'London, England, GB'", step["read"][0])
            self.assertIn("--region global", step["read"][0])
            self.assertNotIn("--city", step["read"][1])
            example_blocks = step["input"]["section"][1]
            self.assertEqual(example_blocks[-1][1], "Life · London")

            # zh-CN example label uses 本地生活 · <City>.
            zh_context = {
                **context,
                "website_language": "zh-CN",
                "city": "上海, 上海, CN",
            }
            zh_step = job_mod.next_step(
                runtime, identifier, "ses_1", zh_context, checkpoint
            )
            self.assertEqual(zh_step["input"]["section"][1][-1][1], "本地生活 · 上海")

            # fresh_news records filled non-life sections, never blocks on omitted life.
            job = {"date": "2026-10-10", "kind": "gm"}
            results = [
                {
                    "command": "news",
                    "exit": 0,
                    "output": {
                        "sections": {
                            "ai": {
                                "selected": [
                                    {
                                        "title": "A",
                                        "links": [
                                            {
                                                "source": "S",
                                                "url": "https://example.org/a",
                                            }
                                        ],
                                    }
                                ],
                                "more": [],
                            },
                            "major": {
                                "selected": [
                                    {
                                        "title": "W",
                                        "links": [
                                            {
                                                "source": "S",
                                                "url": "https://example.org/w",
                                            }
                                        ],
                                    }
                                ],
                                "more": [],
                            },
                            "national": {
                                "selected": [
                                    {
                                        "title": "N",
                                        "links": [
                                            {
                                                "source": "S",
                                                "url": "https://example.org/n",
                                            }
                                        ],
                                    }
                                ],
                                "more": [],
                            },
                            "life": {
                                "selected": [
                                    {
                                        "title": "L",
                                        "links": [
                                            {
                                                "source": "S",
                                                "url": "https://example.org/l",
                                            }
                                        ],
                                    }
                                ],
                                "more": [],
                            },
                        }
                    },
                }
            ]
            job_mod.fresh_news(
                runtime,
                identifier,
                job,
                {**context, "news": {"countries": ["GB"]}},
                results,
            )
            filled = json.loads(job_mod.news_path(runtime, identifier).read_text())
            self.assertNotIn("life", filled)
            self.assertEqual(sorted(filled), ["GB", "ai", "major"])

            story = [["Headline", "Summary.", [["Source", "https://example.org/x"]]]]
            # Omitting Life on a quiet day does NOT block publication.
            without_life = [
                "news",
                [
                    ["news", "AI", story],
                    ["news", "World", story],
                    ["news", "UK", story, "GB"],
                ],
            ]
            self.assertEqual(
                job_mod.news_gaps(
                    runtime,
                    identifier,
                    {**context, "news": {"countries": ["GB"]}},
                    without_life,
                ),
                [],
            )
            # Publishing Life instead of World must NOT misclassify Life as "major"!
            life_without_world = [
                "news",
                [
                    ["news", "AI", story],
                    ["news", "Life · London", story],
                    ["news", "UK", story, "GB"],
                ],
            ]
            self.assertEqual(
                job_mod.news_gaps(
                    runtime,
                    identifier,
                    {**context, "news": {"countries": ["GB"]}},
                    life_without_world,
                ),
                ["major"],
            )
            # Chinese 本地生活 block is also recognized as life, not major.
            zh_life_without_world = [
                "news",
                [
                    ["news", "AI", story],
                    ["news", "本地生活 · 上海", story],
                    ["news", "UK", story, "GB"],
                ],
            ]
            self.assertEqual(
                job_mod.news_gaps(
                    runtime,
                    identifier,
                    {**context, "news": {"countries": ["GB"]}},
                    zh_life_without_world,
                ),
                ["major"],
            )

    def test_briefing_guides_mention_life_and_quiet_day_omission(self):
        self.assertIn("Life", briefing_guides.TEXT["en"]["news"])
        self.assertIn("omit Life", briefing_guides.TEXT["en"]["news"])
        self.assertIn("本地生活", briefing_guides.TEXT["zh-CN"]["news"])
        self.assertIn("省略", briefing_guides.TEXT["zh-CN"]["news"])


if __name__ == "__main__":
    unittest.main()
