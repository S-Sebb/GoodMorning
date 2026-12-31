"""Approved importance policy, collection diagnostics and current-day separation."""

import contextlib
import datetime as dt
import hashlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from support import TEMP_ROOT, frozen_datetime

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.news import news
from goodmorning.news.news_cache import Fetcher, NewsCache, SourceUnavailable
from goodmorning.news.news_rank import POLICY, importance

DAY = dt.date(2026, 10, 8)
UTC = dt.UTC


def item(title, section="ai", hour=12, **extra):
    return {
        "title": title,
        "section": section,
        "date": str(DAY),
        "published": f"{DAY}T{hour:02d}:00:00+00:00",
        "source": "Synthetic",
        "url": "https://example.invalid/"
        + hashlib.sha256(title.encode()).hexdigest()[:16],
        "lean": "unrated",
        **extra,
    }


class QualityTests(unittest.TestCase):
    def test_chinese_headlines_carry_the_same_importance_signals(self):
        disaster = importance(
            news.group_stories([item("台风登陆广东 造成重大伤亡", section="national")])[
                0
            ]
        )
        self.assertTrue(disaster["eligible"])
        self.assertIn("conflict_disaster_or_public_health", disaster["reasons"])
        trade = importance(
            news.group_stories([item("中美贸易战升级", section="major")])[0]
        )
        self.assertNotIn("conflict_disaster_or_public_health", trade["reasons"])
        self.assertIn("public_affairs_or_economic_consequence", trade["reasons"])
        release = importance(
            news.group_stories([item("深度求索发布开源推理大模型")])[0]
        )
        self.assertTrue(release["ai_relevant"])
        self.assertIn("model_or_tool_release", release["reasons"])
        gossip = importance(
            news.group_stories([item("明星演唱会门票秒空", section="major")])[0]
        )
        self.assertFalse(gossip["eligible"])

    def test_unrelated_copyright_lawsuit_is_not_ai_even_from_ai_feed(self):
        story = news.group_stories(
            [
                item(
                    "DistroKid has been quietly taking down songs in response to UMG lawsuit",
                    summary="Music distribution and copyright takedowns.",
                    priority=3,
                )
            ]
        )[0]
        ranked = importance(story)
        self.assertFalse(ranked["eligible"])
        self.assertFalse(ranked["ai_relevant"])
        self.assertEqual(news.select_stories([story], 4), [])
        story["sources"][0]["summary"] = (
            "The lawsuit concerns artificial intelligence music training."
        )
        self.assertTrue(importance(story)["ai_relevant"])

    def test_consequential_release_beats_newer_promotions_and_roundups(self):
        raw = [
            item("Fox News AI Newsletter: tech boom", hour=23),
            item(
                "How Oracle turns days of work into minutes with ChatGPT",
                hour=22,
                role="primary",
            ),
            item(
                "Pollo AI turns creative ideas into campaigns with OpenAI",
                hour=21,
                role="primary",
            ),
            item(
                "Anthropic launches AI security scans for open-source projects", hour=10
            ),
        ]
        selected = news.select_stories(news.group_stories(raw), 4)
        self.assertEqual([story["title"] for story in selected], [raw[-1]["title"]])
        self.assertIn(
            "safety_security_or_governance", selected[0]["ranking"]["reasons"]
        )

    def test_war_or_national_policy_beats_celebrity_and_isolated_trespass(self):
        for section in ("major", "national"):
            raw = [
                item("Prince Harry describes depression after leaving UK", section, 23),
                item("Two men arrested for trespass at RAF base", section, 22),
                item(
                    "Government announces national NHS budget legislation", section, 10
                ),
            ]
            result = news.select_stories(news.group_stories(raw), 4)
            self.assertEqual([story["title"] for story in result], [raw[-1]["title"]])

    def test_popularity_and_political_lean_do_not_turn_promotions_into_major_news(self):
        story = news.group_stories(
            [item("AI newsletter promotion with discount", points=100000)]
        )[0]
        for lean in ("center", "lean-left", "lean-right"):
            story["sources"][0]["lean"] = lean
            self.assertFalse(importance(story)["eligible"])

    def test_primary_model_release_is_not_blindly_excluded(self):
        story = news.group_stories(
            [item("Introducing new open weights reasoning model", role="primary")]
        )[0]
        self.assertTrue(importance(story)["eligible"])
        self.assertIn("first_party_claims", importance(story)["reasons"])

    def test_thin_day_does_not_fill_quota_with_low_signal_items(self):
        # Negative-signal items (opinion/promo/non-AI) never backfill quota.
        result = news.select_stories(
            news.group_stories([item("Opinion: an entertaining AI anecdote")]), 4
        )
        self.assertEqual(result, [])
        # Straight-news relevant item with score 0 is eligible for quiet-day backfill.
        neutral = news.select_stories(
            news.group_stories([item("An entertaining AI anecdote")]), 4
        )
        self.assertEqual(len(neutral), 1)
        self.assertFalse(neutral[0]["ranking"]["eligible"])
        self.assertIn("best_available_on_quiet_day", neutral[0]["ranking"]["reasons"])

    def test_quiet_day_keeps_the_strongest_relevant_stories_in_an_empty_section(self):
        raw = [
            item("Websites are closing their doors to AI agents", priority=2),
            item(
                "Meta removes language that raised AI training concerns",
                hour=11,
                priority=2,
            ),
            item(
                "Replit makes OpenAI its default model, CEO says", hour=10, priority=2
            ),
            item("Show HN: feel how fast a local LLM runs", hour=9, points=500),
            item("Music service removes songs", hour=8, priority=2),
            item(
                "Corrupt officials have nowhere to hide, watchdog warns",
                "national",
                priority=1,
            ),
            item("Opinion: why a cheap import is scary", "national", priority=1),
        ]
        result = news.select_stories(news.group_stories(raw), 4)
        self.assertEqual(
            [story["title"] for story in result],
            [raw[0]["title"], raw[1]["title"], raw[5]["title"]],
        )
        for story in result:
            self.assertFalse(story["ranking"]["eligible"])
            self.assertIn("best_available_on_quiet_day", story["ranking"]["reasons"])

    def test_quiet_day_floor_does_not_pad_a_section_with_eligible_picks(self):
        # A 1-story section tops up to QUIET_DAY_FLOOR (2) with the best straight-news item.
        raw = [
            item("Government approves national NHS budget legislation", "national"),
            item(
                "Corrupt officials have nowhere to hide, watchdog warns",
                "national",
                11,
                priority=1,
            ),
        ]
        result = news.select_stories(news.group_stories(raw), 4)
        self.assertEqual(
            [story["title"] for story in result], [raw[0]["title"], raw[1]["title"]]
        )
        self.assertIn("best_available_on_quiet_day", result[1]["ranking"]["reasons"])
        # Once a section already has QUIET_DAY_FLOOR (2) eligible picks, it does not pad further.
        full = [
            item("Government approves national NHS budget legislation", "national"),
            item("Parliament passes housing reform bill", "national", 13),
            item(
                "Corrupt officials have nowhere to hide, watchdog warns",
                "national",
                11,
                priority=1,
            ),
        ]
        result_full = news.select_stories(news.group_stories(full), 4)
        self.assertEqual(len(result_full), 2)

    def test_broadened_ai_safety_and_industry_signals(self):
        for title, expected_reason in (
            (
                "Google's Gemini AI code breach is being investigated by the FBI",
                "safety_security_or_governance",
            ),
            ("The year AI hacked it all", "safety_security_or_governance"),
            (
                "Google says cutting-edge AI code stolen in Christmas hack",
                "safety_security_or_governance",
            ),
            (
                "Meta AI boss apologises in leaked audio",
                "safety_security_or_governance",
            ),
            ("某AI模型核心代码泄露引发安全调查", "safety_security_or_governance"),
            (
                "South Korea approves funding for public-private frontier AI company",
                "industry_or_infrastructure",
            ),
            (
                "Nvidia funded an explosion of AI companies",
                "industry_or_infrastructure",
            ),
        ):
            ranked = importance(news.group_stories([item(title)])[0])
            self.assertIn(expected_reason, ranked["reasons"], title)
            self.assertTrue(
                ranked["eligible"], f"expected eligible: {title} ({ranked})"
            )

    def test_broadened_major_and_national_signals(self):
        for title, expected_reason in (
            (
                "Cold health alert as Storm Eric threatens to bring snow",
                "conflict_disaster_or_public_health",
            ),
            (
                "Hazardous materials fire forces evacuation orders",
                "conflict_disaster_or_public_health",
            ),
            (
                "Rail strike disrupts commuters across major cities",
                "public_affairs_or_economic_consequence",
            ),
            (
                "China and Japan locked in stand-off over consular appointments",
                "public_affairs_or_economic_consequence",
            ),
            (
                "Ex-lawyer targeted officials for Chinese intelligence",
                "public_affairs_or_economic_consequence",
            ),
            (
                "Fifteen taken to hospital after tower block blaze",
                "conflict_disaster_or_public_health",
            ),
            ("暴雪风暴来袭导致多地撤离", "conflict_disaster_or_public_health"),
            ("外交使馆官员遭逮捕调查", "public_affairs_or_economic_consequence"),
        ):
            ranked = importance(
                news.group_stories([item(title, section="national")])[0]
            )
            self.assertIn(expected_reason, ranked["reasons"], title)
            self.assertTrue(
                ranked["eligible"], f"expected eligible: {title} ({ranked})"
            )

    def test_summary_length_bias_is_capped(self):
        verbose = item(
            "Regional roundup of routine developments",
            "major",
            summary=(
                "This routine note mentions a hurricane and wildfire "
                + "filler " * 30
                + "alongside government parliament sanctions and budget talks."
            ),
            priority=1,
        )
        ranked = importance(news.group_stories([verbose])[0])
        # Total positive context-only bonus across both matched categories is capped at +2.
        self.assertEqual(ranked["score"], 3)
        self.assertFalse(ranked["eligible"])

    def test_hn_engagement_tiers_and_social_penalty(self):
        social_low = news.group_stories(
            [
                item(
                    "Anthropic is making security its top priority",
                    url="https://twitter.com/example/status/1",
                    via="hn",
                    role="discovery",
                    date_basis="submitted",
                    points=25,
                )
            ]
        )[0]
        video_low = news.group_stories(
            [
                item(
                    "Chinese vs. Western interpretations of AI safety [video]",
                    url="https://youtube.com/watch?v=abc",
                    via="hn",
                    role="discovery",
                    date_basis="submitted",
                    points=40,
                )
            ]
        )[0]
        high_eng = news.group_stories(
            [
                item(
                    "South Korea approves funding for public-private frontier AI company",
                    url="https://koreajoongangdaily.com/story",
                    via="hn",
                    role="discovery",
                    date_basis="submitted",
                    points=550,
                )
            ]
        )[0]
        self.assertFalse(importance(social_low)["eligible"])
        self.assertFalse(importance(video_low)["eligible"])
        self.assertIn(
            "social_or_video_link_not_reporting", importance(social_low)["reasons"]
        )
        self.assertIn(
            "low_engagement_discovery_link", importance(social_low)["reasons"]
        )
        self.assertTrue(importance(high_eng)["eligible"])
        self.assertIn(
            "high_discussion_interest_not_verification", importance(high_eng)["reasons"]
        )

    def test_quiet_day_excludes_self_promoted_show_hn(self):
        show_hn = item(
            "Show HN: feel how fast a local LLM runs",
            via="hn",
            role="discovery",
            date_basis="published",
            points=150,
            priority=3,
        )
        ranked = importance(news.group_stories([show_hn])[0])
        self.assertGreaterEqual(ranked["score"], 0)
        self.assertFalse(ranked["eligible"])
        self.assertIn("self_promoted_project", ranked["reasons"])
        self.assertEqual(news.select_stories(news.group_stories([show_hn]), 4), [])

    def test_sources_backfill_and_ai_feeds_valid(self):
        cfg = news.load_sources()
        for code in ("US", "CA", "AU"):
            for feed in cfg["countries"][code]:
                self.assertEqual(feed.get("role"), "journalism", feed["name"])
                self.assertEqual(feed.get("priority"), 1, feed["name"])
        ai_names = {f["name"] for f in cfg["feeds"] if f["section"] == "ai"}
        self.assertTrue(
            {"Wired AI", "BBC Technology", "Google AI Blog"}.issubset(ai_names)
        )

    def test_background_mentions_do_not_outrank_the_actual_event(self):
        background = item(
            "Carrier returns home after long deployment",
            "major",
            23,
            summary="Its deployment involved a war and government decisions.",
        )
        event = item("Government signs ceasefire after missile attacks", "major", 10)
        result = news.select_stories(news.group_stories([background, event]), 4)
        self.assertEqual(result[0]["title"], event["title"])
        self.assertFalse(importance(news.group_stories([background])[0])["eligible"])

    def test_opinion_and_sport_are_not_presented_as_straight_public_affairs_news(self):
        for path in ("opinion/world-opinion", "sport/football"):
            story = news.group_stories(
                [
                    item(
                        "Government threatens sanctions after nuclear war",
                        "national",
                        url="https://example.invalid/" + path + "/story",
                    )
                ]
            )[0]
            self.assertFalse(importance(story)["eligible"])
            self.assertNotEqual(importance(story)["genre"], "news")

    def test_trade_war_is_economic_policy_not_armed_conflict(self):
        ranked = importance(
            news.group_stories([item("EU acts to avert China trade war", "major")])[0]
        )
        self.assertNotIn("conflict_disaster_or_public_health", ranked["reasons"])
        self.assertIn("public_affairs_or_economic_consequence", ranked["reasons"])

    def test_diversity_preference_does_not_discard_four_qualified_single_publisher_items(
        self,
    ):
        stories = news.group_stories(
            [
                item(
                    "Government approves NHS budget legislation " + str(i),
                    "national",
                    10 + i,
                )
                for i in range(4)
            ]
        )
        self.assertEqual(len(news.select_stories(stories, 4)), 4)

    def test_default_policy_has_one_report_namespace(self):
        cfg = {"feeds": [], "countries": {"GB": []}}
        self.assertEqual(
            news.context_key("UTC", "GB", cfg),
            news.context_key("UTC", "GB", {**cfg, "ranking_policy": POLICY}),
        )

    def test_discovery_dates_are_not_claimed_as_publication(self):
        story = news.group_stories(
            [
                item(
                    "OpenAI releases reasoning model",
                    date_basis="submitted",
                    role="discovery",
                )
            ]
        )[0]
        ranked = news.select_stories([story], 4)[0]
        compact = news.compact_story(ranked, 1)
        self.assertEqual(compact["date_basis"], "submitted")
        self.assertIn(
            "discovery_or_update_date_not_publication", compact["ranking"]["reasons"]
        )

    def test_feed_excerpt_can_identify_ai_without_a_title_keyword(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            args = news.parse_args(["--provider", "rss", "--cache-dir", directory])
            cfg = {
                "feeds": [
                    {
                        "name": "Synthetic",
                        "url": "https://example.invalid/feed",
                        "section": "ai",
                    }
                ],
                "ranking_policy": POLICY,
            }
            raw = [
                {
                    "title": "Introducing the new reasoning system",
                    "url": "https://example.invalid/model",
                    "published": dt.datetime(2026, 10, 8, 12, tzinfo=UTC),
                    "summary": "An artificial intelligence reasoning model with public benchmark research.",
                }
            ]
            with patch.object(news, "fetch_rss", return_value=raw):
                result = news.collect(
                    args, DAY, DAY, UTC, cfg, None, DAY + dt.timedelta(days=1)
                )
            self.assertEqual(len(result["stories"]), 1)
            self.assertEqual(result["source_status"][0]["window_items"], 1)

    def test_http_404_is_visible_without_provider_text(self):
        import urllib.error

        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            cache = NewsCache(directory, enabled=False)
            self.addCleanup(cache.close)

            def unavailable(*args, **kwargs):
                raise urllib.error.HTTPError(
                    "https://example.invalid/feed",
                    404,
                    "private provider text",
                    {},
                    None,
                )

            with self.assertRaises(SourceUnavailable) as failure:
                Fetcher(cache, opener=unavailable).get("https://example.invalid/feed")
            self.assertEqual(failure.exception.reason, "HTTP 404")
            self.assertNotIn("private provider text", str(failure.exception))


Clock = frozen_datetime(dt.datetime(2026, 10, 9, 12, tzinfo=UTC))


class LatestTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.tmp.cleanup)

    def test_latest_is_the_24_hours_before_its_cutoff_and_writes_no_report_store(self):
        cfg = {
            "feeds": [
                {
                    "name": "Synthetic",
                    "url": "https://example.invalid/feed",
                    "section": "ai",
                    "ai_topic": True,
                }
            ],
            "ranking_policy": POLICY,
        }
        titles = (
            "OpenAI releases reasoning model",
            "Google DeepMind publishes robotics research",
            "Anthropic launches coding agent",
            "Meta trains open language model",
            "Mistral ships multimodal assistant",
        )
        raw = [
            {
                "title": title,
                "url": "https://example.invalid/" + str(day) + str(hour),
                "published": Clock(2026, 10, day, hour, tzinfo=UTC),
            }
            for title, (day, hour) in zip(
                titles, ((8, 9), (8, 11), (8, 23), (9, 10), (9, 11))
            )
        ]
        output = io.StringIO()
        with (
            patch.object(news.dt, "datetime", Clock),
            patch.object(news, "load_sources", return_value=cfg),
            patch.object(news, "fetch_rss", return_value=raw),
            contextlib.redirect_stdout(output),
        ):
            code = news.main(
                [
                    "--latest",
                    "--as-of",
                    "2026-10-09T10:30:00+00:00",
                    "--provider",
                    "rss",
                    "--timezone",
                    "UTC",
                    "--cache-dir",
                    self.tmp.name,
                    "--format",
                    "json",
                    "--audit",
                ]
            )
        self.assertEqual(code, 0)
        data = json.loads(output.getvalue())
        self.assertEqual(
            (data["since"], data["until"], data["as_of"]),
            ("2026-10-08", "2026-10-09", "2026-10-09T10:30:00+00:00"),
        )
        self.assertEqual(data["scope"], "latest_24h")
        # One period across midnight: 11:00 and 23:00 yesterday and 10:00 today, never before the window or after the cutoff.
        self.assertEqual(
            sorted(story["title"] for story in data["candidates"]), sorted(titles[1:4])
        )

    def test_latest_cutoff_cannot_be_in_the_future(self):
        with (
            patch.object(news.dt, "datetime", Clock),
            self.assertRaises(SystemExit),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            news.main(
                ["--latest", "--as-of", "2026-10-09T12:30:00+00:00", "--no-cache"]
            )

    def test_latest_cannot_silently_mix_with_historical_selection(self):
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
            news.main(["--latest", "--since", "2026-10-08", "--no-cache"])

    def test_discovery_resurfacing_known_old_article_is_not_latest_news(self):
        cfg = {
            "feeds": [
                {
                    "name": "Synthetic",
                    "url": "https://example.invalid/feed",
                    "section": "ai",
                    "ai_topic": True,
                }
            ],
            "ranking_policy": POLICY,
        }
        args = news.parse_args(["--latest", "--cache-dir", self.tmp.name])
        old = {
            "title": "OpenAI releases new reasoning model",
            "url": "https://example.invalid/old",
            "published": Clock(2026, 10, 8, 10, tzinfo=UTC),
        }
        rediscovered = {
            **old,
            "published": Clock(2026, 10, 9, 11, tzinfo=UTC),
            "date_basis": "submitted",
        }
        with (
            patch.object(news.dt, "datetime", Clock),
            patch.object(news, "fetch_rss", return_value=[old]),
            patch.object(news, "fetch_hn", return_value=[rediscovered]),
        ):
            result = news.collect(
                args,
                dt.date(2026, 10, 9),
                dt.date(2026, 10, 9),
                UTC,
                cfg,
                None,
                dt.date(2026, 10, 9),
            )
        self.assertEqual(result["stories"], [])
        self.assertEqual(result["selection"]["resurfaced_discovery_items_excluded"], 1)


if __name__ == "__main__":
    unittest.main()
