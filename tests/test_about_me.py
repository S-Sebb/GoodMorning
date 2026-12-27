import html
import json
import os
import re
import tempfile
import unittest
from pathlib import Path
from urllib.error import HTTPError

from support import TEMP_ROOT, GatewayFixture, HTTPFixture

from goodmorning.runtime_files import profile_fields, set_profile_fields
from goodmorning.web import about_me
from goodmorning.web.briefing_server import BrowserApp

PROFILE = """# Secretary profile

secretary_name: "Mochi"
user_name: ""
city: "Shanghai, CN"
timezone: "Asia/Shanghai"
news_country: "CN"
news_additional_countries: "JP"
anime_updates: "false"
anime_source: "anilist"
anime_account: "samwatches"
anime_titles: "1, 2"
game_sales: "false"
game_country: ""
stock_holdings: ""

## Project roots

- Thesis | /home/sam/thesis | local | read

## Setup rules

- Keep credentials in the environment, never in this file.
"""


class AboutMeTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "profile.md").write_text(PROFILE)
        (self.root / "calendar.config.json").write_text(
            json.dumps({"ics_url": "https://calendar.example.test/private-key.ics"})
        )
        self.app = BrowserApp(self.root)

    def test_only_the_changed_line_is_rewritten_and_missing_fields_join_the_field_block(
        self,
    ):
        set_profile_fields(self.root, {"user_name": "Sam", "weekly_letter": "false"})
        text = (self.root / "profile.md").read_text()
        self.assertEqual(
            text,
            PROFILE.replace('user_name: ""', 'user_name: "Sam"').replace(
                'stock_holdings: ""\n', 'stock_holdings: ""\nweekly_letter: "false"\n'
            ),
        )
        self.assertEqual(profile_fields(self.root)["user_name"], "Sam")

    def test_unsafe_values_and_fields_change_nothing(self):
        for values in (
            {"secretary_name": "x" * 31},
            {"secretary_name": "!!"},
            {"industry": "two\nlines"},
            {"industry": "x" * 301},
            {"City": "Paris"},
            {'city: "Paris"\nx': "y"},
        ):
            with self.assertRaises(ValueError):
                set_profile_fields(self.root, values)
        self.assertEqual((self.root / "profile.md").read_text(), PROFILE)
        target = self.root / "elsewhere.md"
        target.write_text(PROFILE)
        (self.root / "profile.md").unlink()
        os.symlink(target, self.root / "profile.md")
        with self.assertRaises(ValueError):
            set_profile_fields(self.root, {"industry": "Design"})
        self.assertEqual(target.read_text(), PROFILE)

    def test_the_page_saves_text_fields_and_leaves_checked_settings_to_chat(self):
        self.assertEqual(
            about_me.save(self.app, {"field": "industry", "value": " Education "}),
            {"field": "industry", "value": "Education"},
        )
        with self.assertRaises(about_me.Invalid) as error:
            about_me.save(self.app, {"field": "secretary_name", "value": "x" * 31})
        self.assertEqual(str(error.exception), "Use up to 30 characters.")
        for body in (
            {"field": "city", "value": "Paris, FR"},
            {"field": "timezone", "value": "Europe/Paris"},
            {"field": "anime_titles", "value": "9"},
            {"field": "industry"},
            {"field": "industry", "value": 3},
        ):
            with self.assertRaises(ValueError):
                about_me.save(self.app, body)
        fields = profile_fields(self.root)
        self.assertEqual(
            (fields["city"], fields["timezone"], fields["anime_titles"]),
            ("Shanghai, CN", "Asia/Shanghai", "1, 2"),
        )

    def test_public_holidays_are_picked_from_listed_regions(self):
        self.assertIn(
            "Mochi doesn’t know yet",
            self.app_page().split('data-field="holiday_countries"')[1][:400],
        )
        self.assertEqual(
            about_me.save(
                self.app, {"field": "holiday_countries", "value": "gb-sct, CN"}
            ),
            {"field": "holiday_countries", "value": "GB-SCT, CN"},
        )
        self.assertIn(
            'data-holidays="GB-SCT,CN">United Kingdom — Scotland, China<',
            self.app_page(),
        )
        self.assertEqual(
            about_me.save(self.app, {"field": "holiday_countries", "value": ""})[
                "value"
            ],
            "none",
        )
        self.assertIn("No public holidays", self.app_page())
        with self.assertRaises(ValueError):
            about_me.save(self.app, {"field": "holiday_countries", "value": "GB"})
        self.assertEqual(profile_fields(self.root)["holiday_countries"], "none")

    def test_the_birthday_is_a_real_month_and_day(self):
        self.assertIn(
            "Mochi doesn’t know yet",
            self.app_page().split('data-field="birthday"')[1][:400],
        )
        self.assertEqual(
            about_me.save(self.app, {"field": "birthday", "value": "02-29"}),
            {"field": "birthday", "value": "02-29"},
        )
        self.assertIn('data-birthday="02-29">February 29<', self.app_page())
        for wrong in ("02-30", "1994-05-03", "May 3"):
            with self.assertRaises(about_me.Invalid):
                about_me.save(self.app, {"field": "birthday", "value": wrong})
        self.assertEqual(
            about_me.save(self.app, {"field": "birthday", "value": ""})["value"], ""
        )
        self.assertEqual(profile_fields(self.root).get("birthday", ""), "")

    def test_gender_picks_only_the_about_me_icon_and_defaults_to_neutral(self):
        bar = lambda: (
            self.app_page().split('<nav class="edition-switch"')[1].split("</nav>")[0]
        )
        self.assertRegex(
            bar(),
            r'href="/chat">.*?</a><a class="edition-link selected" href="/about-me" data-person="neutral" '
            r'aria-current="page">.*?About me.*?</a>$',
        )
        for saved, person in (
            ("woman", "woman"),
            ("man", "man"),
            ("unspecified", "neutral"),
        ):
            self.assertEqual(
                about_me.save(self.app, {"field": "gender", "value": saved}),
                {"field": "gender", "value": saved},
            )
            self.assertIn(f'data-person="{person}"', bar())
        with self.assertRaises(ValueError):
            about_me.save(self.app, {"field": "gender", "value": "female"})
        self.assertEqual(profile_fields(self.root)["gender"], "unspecified")

    def test_extras_switch_back_on_only_after_chat_set_them_up(self):
        self.assertEqual(
            about_me.save(self.app, {"field": "anime_updates", "value": "true"})[
                "value"
            ],
            "true",
        )
        self.assertEqual(
            about_me.save(self.app, {"field": "weekly_letter", "value": "false"})[
                "value"
            ],
            "false",
        )
        for key in ("game_sales", "stock_report"):
            with self.assertRaises(about_me.Invalid):
                about_me.save(self.app, {"field": key, "value": "true"})
        with self.assertRaises(ValueError):
            about_me.save(self.app, {"field": "anime_updates", "value": "yes"})
        fields = profile_fields(self.root)
        self.assertEqual(
            (fields["anime_updates"], fields["anime_titles"], fields["game_sales"]),
            ("true", "1, 2", "false"),
        )

    def test_holdings_show_as_a_table_with_names_from_the_last_read_and_the_rest_behind_show_all(
        self,
    ):
        held = [
            "sh600519:100:1650.5",
            "usAAPL:12.5",
            "sz000858:2000:142",
            "sh601318:300",
            "usMSFT:3:410",
            "sh600036:1000:35.2",
        ]
        set_profile_fields(
            self.root, {"stock_report": "true", "stock_holdings": ",".join(held)}
        )
        (self.root / "browser-stocks").mkdir()
        # An older read named fewer holdings; the newest wins, and holdings it never named keep their code alone.
        (self.root / "browser-stocks" / "2026-11-01.json").write_text(
            json.dumps(["holdings", [["sh601318", "Old name"]]])
        )
        (self.root / "browser-stocks" / "2026-11-04.json").write_text(
            json.dumps(
                ["holdings", [["sh600519", "贵州茅台 & Co"], ["usAAPL", "Apple"]]],
                ensure_ascii=False,
            )
        )
        page = self.app_page()
        stocks = page[
            page.index('data-field="stock_report"') : page.index(
                'data-field="weekly_letter"'
            )
        ]
        rows = re.findall(
            r'<tr( hidden)?><th scope="row">(.*?)</th><td>(.*?)</td><td>(.*?)</td></tr>',
            stocks,
        )
        self.assertEqual(
            rows[:3],
            [
                (
                    "",
                    '<span data-content>贵州茅台 & Co</span><span class="about-code">600519</span>',
                    "100",
                    "¥1,650.50",
                ),
                (
                    "",
                    '<span data-content>Apple</span><span class="about-code">AAPL</span>',
                    "12.5",
                    "",
                ),
                ("", '<span class="about-code">000858</span>', "2,000", "¥142.00"),
            ],
        )
        self.assertEqual([row[0] for row in rows], [""] * 5 + [" hidden"])
        self.assertNotIn("Old name", stocks)
        self.assertRegex(
            stocks,
            r'<button class="about-more" type="button" aria-expanded="false"><span class="about-all">.*?Show all \(6\)',
        )
        self.assertIn(
            'role="switch" aria-checked="true" data-switch="stock_report"', stocks
        )
        set_profile_fields(self.root, {"stock_holdings": ",".join(held[:5])})
        self.assertNotIn("about-more", self.app_page())

    def test_the_page_shows_the_profile_but_never_private_links_ids_or_paths(self):
        page = self.app_page()
        for text in (
            "Mochi",
            "Shanghai, CN",
            'data-countries="CN,JP"',
            "AniList",
            "Your watching list and 2 more shows",
            "Connected",
            'data-quick-ask="I’d like to change my location."',
        ):
            self.assertIn(text, page)
        for secret in ("private-key", "samwatches", "/home/sam", "read"):
            self.assertNotIn(secret, re.sub(r"<[^>]+>", " ", page.split("<main", 1)[1]))
        extras = page[
            page.index('id="about-extras"') : page.index('id="about-calendar"')
        ]
        self.assertEqual(
            extras.count('class="about-switch"'), 2
        )  # Episodes and the weekly letter; games and stocks were never set up.
        self.assertIn("Ask Mochi to change this", page)
        set_profile_fields(self.root, {"secretary_name": ""})
        page = self.app_page()
        self.assertIn("Your secretary’s notes about you", page)
        self.assertIn("Ask your secretary to change this", page)
        self.assertIn("Your secretary doesn’t know yet", page)

    def app_page(self):
        class Resources:
            urls = {}

            def rewrite(self, text):
                return text

        self.app.resources = Resources()
        return html.unescape(about_me.page(self.app).decode())


class AboutMeHTTPTests(HTTPFixture):
    def test_saving_needs_this_viewer_csrf_and_origin(self):
        for headers in (
            {"X-Briefing-CSRF": "wrong"},
            {"Origin": "https://evil.example"},
        ):
            with self.assertRaises(HTTPError) as error:
                self.request(
                    "/api/about-me", {"field": "industry", "value": "Forged"}, headers
                )
            self.assertEqual(error.exception.code, 403)
            error.exception.close()
        self.assertNotIn("industry", profile_fields(self.root))
        self.assertEqual(
            self.request("/api/about-me", {"field": "industry", "value": "Design"}),
            {"field": "industry", "value": "Design"},
        )
        with self.assertRaises(HTTPError) as error:
            self.request("/api/about-me", {"field": "user_name", "value": "!!"})
        self.assertEqual(
            (error.exception.code, json.load(error.exception)["error"]),
            (400, "Include at least one letter or number."),
        )
        error.exception.close()
        for bad_field in (123, None, ["industry"]):
            with self.assertRaises(HTTPError) as error:
                self.request("/api/about-me", {"field": bad_field, "value": "Design"})
            self.assertEqual(error.exception.code, 400)
            error.exception.close()


class AboutMeGatewayTests(GatewayFixture):
    def test_the_gateway_forwards_the_page_and_checked_saves_to_the_signed_in_account(
        self,
    ):
        self.permanent()
        status, _, page = self.request("/about-me")
        self.assertEqual(status, 200)
        status, _, _ = self.request(
            "/api/about-me",
            {"field": "industry", "value": "Design"},
            headers={"X-Briefing-CSRF": "wrong"},
        )
        self.assertEqual(status, 403)
        status, _, _ = self.request(
            "/api/about-me", {"field": "industry", "value": "Design"}
        )
        self.assertEqual(status, 202)
        self.assertEqual(
            [path for path, _ in self.received], ["/about-me", "/api/about-me"]
        )


if __name__ == "__main__":
    unittest.main()
