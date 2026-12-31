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
    def test_only_bing_thumbnail_http_urls_are_upgraded(self):
        import xml.etree.ElementTree as ET

        item = ET.Element("item")
        image = ET.SubElement(item, "{urn:News}Image")
        image.text = "http://www.bing.com/th?id=ONUT.example&pid=News"
        self.assertEqual(
            news_life._extract_item_image(item),
            "https://www.bing.com/th?id=ONUT.example&pid=News",
        )
        for url in (
            "http://evil.example/img.jpg",
            "http://evil.example/th",
            "http://www.bing.com/other",
            "http://www.bing.com/thing",
        ):
            image.text = url
            self.assertIsNone(news_life._extract_item_image(item))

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
        # Private / loopback / shorthand IPv4 / credential / non-http / raw Bing URLs are rejected.
        for bad in (
            "http://www.bing.com/news/apiclick.aspx?url=http%3A%2F%2F127.0.0.1%2Fsecret",
            "http://www.bing.com/news/apiclick.aspx?url=http%3A%2F%2F169.254.169.254%2Flatest",
            "http://www.bing.com/news/apiclick.aspx?url=file%3A%2F%2F%2Fetc%2Fpasswd",
            "http://127.1/secret",
            "http://2130706433/secret",
            "http://0x7f000001/secret",
            "https://example.org:99999/badport",
            "https://www.bing.com/news/search?q=London",
            "https://www.bing.com/ck/a?u=opaque",
            "https://user:pass@example.org/story",
            "http://localhost/admin",
        ):
            with self.subTest(bad=bad):
                self.assertEqual(news_life.decode_redirect_url(bad), "")

    def test_alias_scoping_admin1_queries_multi_city_feeds_and_wrong_place_patterns(
        self,
    ):
        # Homonyms must NOT inherit foreign transit/airport aliases.
        for city_str, region, forbidden in (
            ("London, Ontario, CA", "global", ("tfl", "overground", "heathrow")),
            ("Birmingham, Alabama, US", "global", ("west midlands",)),
            (
                "Manchester, New Hampshire, US",
                "global",
                ("metrolink", "greater manchester"),
            ),
            ("Melbourne, Florida, US", "global", ("ptv", "yarra trams")),
            ("Sydney, Nova Scotia, CA", "global", ("transport for nsw",)),
        ):
            with self.subTest(city=city_str):
                loc = news_life.resolve_location(city_str, region, offline=True)
                terms = {t.casefold() for t in news_life.location_terms(loc)}
                for bad_alias in forbidden:
                    self.assertNotIn(bad_alias, terms)

        # Bare generic words "subway" / "metro" are excluded from NY / Washington aliases.
        ny = news_life.resolve_location(
            "New York, New York, US", "global", offline=True
        )
        self.assertNotIn("subway", {t.casefold() for t in news_life.location_terms(ny)})
        dc = news_life.resolve_location(
            "Washington, District of Columbia, US", "global", offline=True
        )
        self.assertNotIn("metro", {t.casefold() for t in news_life.location_terms(dc)})

        # Chinese-script Shanghai gets Shanghai aliases too.
        sh_zh = news_life.resolve_location("上海, CN", "mainland-china", offline=True)
        sh_terms = set(news_life.location_terms(sh_zh))
        self.assertIn("申城", sh_terms)
        self.assertIn("浦东", sh_terms)
        self.assertIn("虹桥", sh_terms)

        # Ambiguous US cities include admin1 in Bing queries and reject each other's state.
        sp_il = news_life.resolve_location(
            "Springfield, Illinois, US", "global", offline=True
        )
        sp_mo = news_life.resolve_location(
            "Springfield, Missouri, US", "global", offline=True
        )
        il_urls = [f["url"] for f in news_life.build_life_feeds(sp_il)]
        mo_urls = [f["url"] for f in news_life.build_life_feeds(sp_mo)]
        self.assertNotEqual(il_urls, mo_urls)
        self.assertTrue(all("Illinois" in u for u in il_urls))
        self.assertTrue(all("Missouri" in u for u in mo_urls))
        self.assertTrue(
            news_life._wrong_place_pattern(sp_il).search("Springfield, MO traffic")
        )
        self.assertFalse(
            news_life._wrong_place_pattern(sp_il).search("Springfield, IL traffic")
        )
        self.assertTrue(
            news_life._wrong_place_pattern(sp_mo).search("Springfield, Illinois storm")
        )

        # Multi-city/county/regional feeds apply locality filtering (including Cambridge vs Peterborough).
        for city_str, feed_name in (
            ("Vancouver, British Columbia, CA", "CBC BC"),
            ("Victoria, British Columbia, CA", "CBC BC"),
            ("Cambridge, England, GB", "BBC Cambridgeshire"),
            ("Edinburgh, Scotland, GB", "BBC Edinburgh"),
            ("Oxford, England, GB", "BBC Oxford"),
            ("Leeds, England, GB", "BBC Leeds"),
            ("Liverpool, England, GB", "BBC Merseyside"),
            ("Birmingham, England, GB", "BBC Birmingham"),
            ("Glasgow, Scotland, GB", "BBC Glasgow"),
            ("Melbourne, Victoria, AU", "ABC Melbourne"),
        ):
            with self.subTest(city=city_str, feed=feed_name):
                loc = news_life.resolve_location(city_str, "global", offline=True)
                feed = next(
                    f for f in news_life.build_life_feeds(loc) if f["name"] == feed_name
                )
                self.assertTrue(feed["location_terms"])

        # Cambridge user must NOT receive a Peterborough disruption from BBC Cambridgeshire.
        cam = news_life.resolve_location(
            "Cambridge, England, GB", "global", offline=True
        )
        cam_feed = next(
            f
            for f in news_life.build_life_feeds(cam)
            if f["name"] == "BBC Cambridgeshire"
        )
        cam_xml = b"""<?xml version="1.0" encoding="utf-8"?>
        <rss version="2.0"><channel>
          <item>
            <title>Road closures announced in Peterborough city centre</title>
            <link>https://www.bbc.co.uk/news/articles/peterborough1</link>
            <description>Peterborough council closes roads for repairs.</description>
            <pubDate>Thu, 08 Oct 2026 10:00:00 GMT</pubDate>
          </item>
          <item>
            <title>Cambridge rail services disrupted after signal fault</title>
            <link>https://www.bbc.co.uk/news/articles/cambridge1</link>
            <description>Commuters in Cambridge face delays.</description>
            <pubDate>Thu, 08 Oct 2026 10:00:00 GMT</pubDate>
          </item>
        </channel></rss>"""
        cam_items = news_life.fetch_life_rss(
            cam_feed["url"],
            8,
            lambda url, timeout: cam_xml,
            location_terms=cam_feed["location_terms"],
            wrong_place_re=cam_feed["wrong_place_re"],
        )
        self.assertEqual(
            [i["title"] for i in cam_items],
            ["Cambridge rail services disrupted after signal fault"],
        )

        # 2-letter postal codes stay strictly uppercase so English prose ("London, in ...", "London, on ...")
        # is never rejected, while actual state/province codes and full names ARE rejected.
        lon_uk = news_life.resolve_location(
            "London, England, GB", "global", offline=True
        )
        lon_re = news_life._wrong_place_pattern(lon_uk)
        self.assertIsNone(lon_re.search("London, in a severe weather warning"))
        self.assertIsNone(lon_re.search("London, on Monday morning"))
        self.assertIsNone(lon_re.search("London, or nearby boroughs"))
        self.assertIsNotNone(lon_re.search("London, ON transit strike"))
        self.assertIsNotNone(lon_re.search("london, ontario weather alert"))

        cam_re = news_life._wrong_place_pattern(cam)
        self.assertIsNotNone(cam_re.search("CAMBRIDGE, MA snow emergency"))
        self.assertIsNotNone(cam_re.search("Cambridge, MA snow emergency"))
        self.assertIsNone(cam_re.search("Cambridge, in severe weather warning"))

        man_uk = news_life.resolve_location(
            "Manchester, England, GB", "global", offline=True
        )
        man_re = news_life._wrong_place_pattern(man_uk)
        for state in ("NH", "CT", "NJ", "ME", "VT", "RI", "DE", "WV"):
            with self.subTest(state=state):
                self.assertIsNotNone(man_re.search(f"manchester, {state} road closure"))
        self.assertIsNotNone(man_re.search("manchester, new hampshire road closure"))
        self.assertIsNone(man_re.search("Manchester, me and my commute"))

    def test_chinese_pinyin_homonyms_resolve_by_province_and_coordinates(self):
        cases = [
            ("Suzhou, Anhui, CN", "宿州"),
            ("Suzhou, Jiangsu, CN", "苏州"),
            ("Taizhou, Jiangsu, CN", "泰州"),
            ("Taizhou, Zhejiang, CN", "台州"),
            ("Fuzhou, Fujian, CN", "福州"),
            ("Fuzhou, Jiangxi, CN", "抚州"),
        ]
        for city_str, expected_zh in cases:
            with self.subTest(city=city_str):
                loc = news_life.resolve_location(
                    city_str, "mainland-china", offline=True
                )
                self.assertEqual(loc["zh_city"], expected_zh)

        # Online lookup prefers coordinate / admin1 match over the first CN hit.
        fake_response = {
            "results": [
                {
                    "name": "苏州市",
                    "admin1": "江苏",
                    "country_code": "CN",
                    "latitude": 31.30,
                    "longitude": 120.60,
                },
                {
                    "name": "宿州市",
                    "admin1": "安徽",
                    "country_code": "CN",
                    "latitude": 33.64,
                    "longitude": 116.98,
                },
            ]
        }
        with patch.object(
            news_life.weather, "http_get_json", return_value=fake_response
        ):
            self.assertEqual(
                news_life._lookup_china_zh_name(
                    "Suzhou", admin1="Anhui", latitude=33.63, longitude=116.97
                ),
                "宿州",
            )
            self.assertEqual(
                news_life._lookup_china_zh_name("Suzhou", admin1="Anhui"),
                "宿州",
            )
            self.assertEqual(
                news_life._lookup_china_zh_name("Suzhou", admin1="Jiangsu"),
                "苏州",
            )

    def test_resolve_location_does_not_cache_transient_failures_and_validates_cache(
        self,
    ):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as tmp:
            attempts = []

            def flaky_geo(city, timeout=8):
                attempts.append(city)
                if len(attempts) == 1:
                    raise RuntimeError("transient network error")
                return {
                    "latitude": 47.6062,
                    "longitude": -122.3321,
                    "city": "Seattle",
                    "country": "US",
                    "admin1": "Washington",
                }

            first = news_life.resolve_location(
                "Seattle, Washington, US", "global", cache_dir=tmp, geocode_fn=flaky_geo
            )
            self.assertEqual(first["city"], "Seattle")
            # Failed first call must NOT poison the cache — second call must retry.
            second = news_life.resolve_location(
                "Seattle, Washington, US", "global", cache_dir=tmp, geocode_fn=flaky_geo
            )
            self.assertEqual(second["country"], "US")
            self.assertEqual(len(attempts), 2)
            # Third call now hits the valid disk cache.
            third = news_life.resolve_location(
                "Seattle, Washington, US", "global", cache_dir=tmp, geocode_fn=flaky_geo
            )
            self.assertEqual(third, second)
            self.assertEqual(len(attempts), 2)

            # Corrupt/symlinked cache entries are safely ignored.
            cache_dir = Path(tmp) / "life_geocode"
            bad_file = cache_dir / "bad.json"
            bad_file.write_text(
                json.dumps({"v": 1, "fetched_at": 9999999999.0, "data": {"city": 123}})
            )
            self.assertIsNone(news_life._read_geo_cache(bad_file))
            sym = cache_dir / "link.json"
            sym.symlink_to(bad_file)
            self.assertIsNone(news_life._read_geo_cache(sym))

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

        # Unsafe DOCTYPE / ENTITY XML is rejected anywhere in the document (including past 4 KiB).
        xxe = b'<?xml version="1.0"?><!DOCTYPE foo [<!ENTITY xxe "bad">]><rss><channel/></rss>'
        with self.assertRaises(ValueError):
            news_life.fetch_life_rss(
                "https://www.bing.com/news/search?q=London&format=rss",
                8,
                lambda url, timeout: xxe,
            )
        late_xxe = (
            b'<?xml version="1.0"?>'
            + b"<!-- "
            + (b"x" * 5000)
            + b' --><!ENTITY late "bad"><rss><channel/></rss>'
        )
        with self.assertRaises(ValueError):
            news_life.fetch_life_rss(
                "https://www.bing.com/news/search?q=London&format=rss",
                8,
                lambda url, timeout: late_xxe,
            )
        # Atom <feed> root is rejected because fetch_life_rss only parses RSS <item>.
        atom = b'<?xml version="1.0"?><feed xmlns="http://www.w3.org/2005/Atom"><entry><title>Hi</title></entry></feed>'
        with self.assertRaises(ValueError):
            news_life.fetch_life_rss(
                "https://example.org/atom.xml",
                8,
                lambda url, timeout: atom,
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
            "London road closures for World Cup final",
            "London road closures for concert",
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
            "London striker scores twice",
            "London football team trains ahead of final",
            "Man stabbed at London bus station",
            "Arsenal defeats Chelsea 2-1",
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

        # Backfill ordering: a shared URL promoted into national via QUIET_DAY_FLOOR must NOT also appear in life.
        backfill_url = "https://www.bbc.co.uk/news/articles/c99999"
        quiet_national = {
            "title": "Overground line weekend closures planned for London",
            "section": "national",
            "date": str(DAY),
            "published": f"{DAY}T10:00:00+00:00",
            "source": "BBC UK",
            "url": backfill_url + "?at_medium=RSS&at_campaign=rss",
            "lean": "center",
            "priority": 1,
        }
        same_as_life = life_item(
            "Overground line weekend closures planned for London",
            hour=10,
            url=backfill_url,
        )
        backfill_selected = news.select_stories(
            news.group_stories([quiet_national, same_as_life]), 4
        )
        self.assertEqual([s["section"] for s in backfill_selected], ["national"])
        self.assertEqual(
            news.canonical_url(backfill_url + "?at_medium=RSS&at_campaign=rss"),
            backfill_url,
        )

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

            # --sections supports "life" explicitly, exits 0 on quiet day, and omits empty Life heading in Markdown.
            self.assertEqual(news.parse_sections("life"), ("life",))
            self.assertEqual(news.parse_sections("major,life"), ("major", "life"))
            md = news.to_markdown(
                [],
                DAY,
                DAY,
                4,
                [],
                country=None,
                sections=("life",),
                city="Hallstatt, Upper Austria, AT",
            )
            self.assertNotIn("### Life news", md)
            import contextlib
            import io

            with (
                patch.object(news, "load_sources", return_value=cfg),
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
                contextlib.redirect_stdout(io.StringIO()) as quiet_out,
                contextlib.redirect_stderr(io.StringIO()) as quiet_err,
            ):
                exit_code = news.main(
                    [
                        "--latest",
                        "--city",
                        "Hallstatt, Upper Austria, AT",
                        "--region",
                        "global",
                        "--sections",
                        "life",
                        "--no-cache",
                        "--format",
                        "json",
                        "--view",
                        "sections",
                    ]
                )
            self.assertEqual(exit_code, 0, quiet_err.getvalue())
            self.assertEqual(
                json.loads(quiet_out.getvalue())["sections"]["life"]["selected"], []
            )


class BriefingJobAndUiLifeTests(unittest.TestCase):
    def test_is_life_category_and_ui_json_kind(self):
        for label in (
            "Life",
            "Life · London",
            "Life：London",
            "Life - Seattle",
            "民生",
            "民生 · 上海",
            "民生：上海",
            "本地生活 · 上海",
        ):
            with self.subTest(label=label):
                self.assertTrue(native.is_life_category(label))
        for non_life in (
            "Lifestyle",
            "Life Sciences",
            "民生指南",
            "民生银行",
            "本地生活指南",
        ):
            with self.subTest(non_life=non_life):
                self.assertFalse(native.is_life_category(non_life))

        story = [["Headline", "Summary.", [["BBC", "https://example.org/s"]]]]
        self.assertEqual(
            ui_json._news_block(["news", "Life · London", story], {})["kind"], "life"
        )
        self.assertEqual(
            ui_json._news_block(["news", "Life：London", story], {})["kind"], "life"
        )
        self.assertEqual(
            ui_json._news_block(["news", "民生 · 上海", story], {})["kind"], "life"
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
        self.assertEqual(
            ui_json._news_block(["news", "Life Sciences", story], {})["kind"], "world"
        )
        # Document validation accepts 3-element Life news blocks unchanged.
        native.block(["news", "Life · London", story], "news")
        native.block(["news", "民生 · 上海", story], "news")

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

            # zh-CN example label uses 民生 · <City>.
            zh_context = {
                **context,
                "website_language": "zh-CN",
                "city": "上海, 上海, CN",
            }
            zh_step = job_mod.next_step(
                runtime, identifier, "ses_1", zh_context, checkpoint
            )
            self.assertEqual(zh_step["input"]["section"][1][-1][1], "民生 · 上海")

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
            # Chinese 民生 block is also recognized as life, not major.
            zh_life_without_world = [
                "news",
                [
                    ["news", "AI", story],
                    ["news", "民生 · 上海", story],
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

            # Cross-country fresh_news dedup: a URL selected in country #2 (CN) is removed from life and refilled from eligible more.
            multi_results = [
                {
                    "command": "news1",
                    "exit": 0,
                    "output": {
                        "sections": {
                            "ai": {
                                "selected": [
                                    {
                                        "title": "A",
                                        "eligible": True,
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
                                        "eligible": True,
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
                                        "title": "GB1",
                                        "eligible": True,
                                        "links": [
                                            {
                                                "source": "S",
                                                "url": "https://example.org/gb1",
                                            }
                                        ],
                                    }
                                ],
                                "more": [],
                            },
                            "life": {
                                "selected": [
                                    {
                                        "title": "Shared CN",
                                        "eligible": True,
                                        "links": [
                                            {
                                                "source": "BBC",
                                                "url": "https://www.bbc.co.uk/news/articles/shared",
                                            }
                                        ],
                                    }
                                ],
                                "more": [
                                    {
                                        "title": "Local Refill",
                                        "eligible": True,
                                        "links": [
                                            {
                                                "source": "Local",
                                                "url": "https://example.org/local-refill",
                                            }
                                        ],
                                    }
                                ],
                            },
                        }
                    },
                },
                {
                    "command": "news2",
                    "exit": 0,
                    "output": {
                        "sections": {
                            "national": {
                                "selected": [
                                    {
                                        "title": "Shared CN",
                                        "eligible": True,
                                        "links": [
                                            {
                                                "source": "BBC",
                                                "url": "https://www.bbc.co.uk/news/articles/shared?at_medium=RSS",
                                            }
                                        ],
                                    }
                                ],
                                "more": [],
                            }
                        }
                    },
                },
            ]
            job_mod.fresh_news(runtime, identifier, job, context, multi_results)
            life_after = multi_results[0]["output"]["sections"]["life"]
            self.assertEqual(
                [s["title"] for s in life_after["selected"]], ["Local Refill"]
            )

    def test_briefing_guides_mention_life_and_quiet_day_omission(self):
        self.assertIn("Life", briefing_guides.TEXT["en"]["news"])
        self.assertIn("omit Life", briefing_guides.TEXT["en"]["news"])
        self.assertIn("民生", briefing_guides.TEXT["zh-CN"]["news"])
        self.assertIn("省略", briefing_guides.TEXT["zh-CN"]["news"])


if __name__ == "__main__":
    unittest.main()
