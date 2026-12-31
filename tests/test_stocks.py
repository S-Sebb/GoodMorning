"""Stock gain/loss: Tencent reads, closed sessions, the code-owned block and its evening section."""

import json
import os
import sys
import tempfile
import unittest
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from unittest.mock import patch

from support import TEMP_ROOT, offline_provider_reads

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning import stocks
from goodmorning.briefings import briefing_document as native
from goodmorning.briefings.briefing_job import act
from goodmorning.briefings.briefing_preflight import answer
from goodmorning.briefings.briefing_preflight import initialize as preflight
from goodmorning.records.inbox_store import initialize
from goodmorning.web import language as ui
from goodmorning.web.briefing_server import BrowserApp

DAY = "2026-10-19"
# 22:00 in Shanghai: A-shares closed today, New York is mid-session.
NIGHT = datetime(2026, 10, 19, 14, tzinfo=UTC)
# symbol: (Chinese name, provider code, English name, daily bars as (date, close, volume[, corporate action]))
MARKET = {
    "sh600519": (
        "贵州茅台",
        "600519",
        "",
        [("2026-10-16", 1329.0, 9), ("2026-10-19", 1324.97, 9)],
    ),
    "sz000001": (
        "平安银行",
        "000001",
        "",
        [("2026-10-16", 11.5, 9), ("2026-10-19", 11.65, 9)],
    ),
    "sz000002": (
        "万科A",
        "000002",
        "",
        [("2026-10-15", 7.1, 9), ("2026-10-16", 7.0, 9)],
    ),
    "usAAPL": (
        "苹果",
        "AAPL.OQ",
        "Apple Inc.",
        [("2026-10-15", 342.0, 9), ("2026-10-16", 343.46, 9), ("2026-10-19", 344.9, 9)],
    ),
    # Ex-dividend tonight, under the quote feed's cut name; a bonus issue two days before.
    "sh601628": (
        "XD中国人",
        "601628",
        "",
        [
            (
                "2026-10-15",
                34.19,
                9,
                {"fh_sh": "2.1", "cqr": "2026-10-15", "FHcontent": "10派2.1元"},
            ),
            (
                "2026-10-16",
                34.12,
                9,
                {"fh_sh": "0", "cqr": "2026-10-16", "FHcontent": "10送2股"},
            ),
            (
                "2026-10-19",
                34.4,
                9,
                {
                    "fh_sh": "3.58",
                    "djr": "2026-10-16",
                    "cqr": "2026-10-19",
                    "FHcontent": "10派3.58元",
                },
            ),
        ],
    ),
    "usMSFT": (
        "微软",
        "MSFT.OQ",
        "Microsoft Corporation",
        [
            (
                "2026-10-15",
                520.0,
                9,
                {"FHcontent": "每股分配0.83美元", "cqr": "2026-10-15"},
            ),
            ("2026-10-16", 529.05, 9),
        ],
    ),
}

# Index code: daily closes; New York's 19 October bar is still trading at NIGHT.
INDEX = {
    "sh000001": [("2026-10-16", 3600.0), (DAY, 3618.0)],
    "sh000300": [("2026-10-16", 4000.0), (DAY, 3980.0)],
    "sz399006": [("2026-10-16", 2600.0), (DAY, 2626.0)],
    "us.INX": [("2026-10-15", 7600.0), ("2026-10-16", 7676.0), (DAY, 7700.0)],
    "us.IXIC": [("2026-10-15", 26000.0), ("2026-10-16", 25740.0), (DAY, 25800.0)],
    "us.DJI": [("2026-10-15", 52000.0), ("2026-10-16", 52052.0), (DAY, 52100.0)],
}
OVERVIEW = [
    ["sh000001", DAY, 3618.0, 3600.0],
    ["sh000300", DAY, 3980.0, 4000.0],
    ["sz399006", DAY, 2626.0, 2600.0],
    ["us.INX", "2026-10-16", 7676.0, 7600.0],
    ["us.IXIC", "2026-10-16", 25740.0, 26000.0],
    ["us.DJI", "2026-10-16", 52052.0, 52000.0],
]


def fake_tencent(url, cache=None, encoding="utf-8"):
    if url.startswith(stocks.SZSE_CALENDAR):
        # Weekdays trade except National Day week; 2027 is not announced yet.
        first = date.fromisoformat(url[len(stocks.SZSE_CALENDAR) :] + "-01")
        days = (
            [
                first + timedelta(days=n)
                for n in range(31)
                if (first + timedelta(days=n)).month == first.month
            ]
            if first.year < 2027
            else []
        )
        return json.dumps(
            {
                "data": [
                    {
                        "jyrq": day.isoformat(),
                        "jybz": "1"
                        if day.weekday() < 5
                        and not date(2026, 10, 1) <= day <= date(2026, 10, 7)
                        else "0",
                    }
                    for day in days
                ]
            }
        )
    if url.startswith(stocks.QUOTE):
        lines = []
        for symbol in url[len(stocks.QUOTE) :].split(","):
            if symbol in MARKET:
                name, code, english, series = MARKET[symbol]
                fields = [""] * 50
                fields[1], fields[2], fields[3], fields[46] = (
                    name,
                    code,
                    str(series[-1][1]),
                    english,
                )
                lines.append(f'v_{symbol}="{"~".join(fields)}";')
        return "\n".join(lines)
    if url.startswith(stocks.KLINE):
        code = url[len(stocks.KLINE) :].split(",")[0]
        if code in INDEX:
            return json.dumps(
                {
                    "data": {
                        code: {
                            "day": [
                                [day, "0", str(close), "0", "0", "9"]
                                for day, close in INDEX[code]
                            ]
                        }
                    }
                }
            )
        symbol = next(
            key
            for key, value in MARKET.items()
            if (key[:2] + value[1] if key.startswith("us") else key) == code
        )
        return json.dumps(
            {
                "data": {
                    code: {
                        "qfqday": [
                            [day, "0", str(close), "0", "0", str(volume), *event]
                            for day, close, volume, *event in MARKET[symbol][3]
                        ]
                    }
                }
            }
        )
    if "601628" in url:
        return 'v_hint="sh~601628~\\u4e2d\\u56fd\\u4eba\\u5bff~zgrs~GP-A"'
    return 'v_hint="sh~600519~\\u8d35\\u5dde\\u8305\\u53f0~gzmt~GP-A^sh~000001~\\u4e0a\\u8bc1\\u6307\\u6570~szzs~ZS^us~brk.b.n~Berkshire~bks~GP"'


class StockTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        request = patch.object(stocks, "request", fake_tencent)
        request.start()
        self.addCleanup(request.stop)

    def read(self, holdings, language="en", now=NIGHT):
        (self.root / "profile.md").write_text(
            f'timezone: Asia/Shanghai\nstock_report: "true"\nstock_holdings: "{holdings}"\n'
        )
        return stocks.report(self.root, language, now=now)

    def test_each_market_reports_its_latest_closed_session(self):
        result = self.read("sh600519:100:1450, usAAPL:30, sz000001:2000")
        # Tonight's A-share close; Apple's 19 October bar is still trading, so Friday's session is reported,
        # and New York's due session (Sunday) never happened.
        self.assertEqual(
            result["block"],
            [
                "holdings",
                [
                    [
                        "sz000001",
                        "平安银行",
                        DAY,
                        2000,
                        11.65,
                        11.5,
                        None,
                        "CNY",
                        0.0,
                        0.0,
                        False,
                    ],
                    [
                        "sh600519",
                        "贵州茅台",
                        DAY,
                        100,
                        1324.97,
                        1329.0,
                        1450,
                        "CNY",
                        0.0,
                        0.0,
                        False,
                    ],
                    [
                        "usAAPL",
                        "Apple Inc.",
                        "2026-10-16",
                        30,
                        343.46,
                        342.0,
                        None,
                        "USD",
                        0.0,
                        0.0,
                        False,
                    ],
                ],
                {"USD": {"closed": "2026-10-18", "next": DAY}},
                OVERVIEW,
            ],
        )
        cny, usd = result["markets"]
        self.assertEqual(
            (
                cny["market"],
                cny["day_change"],
                cny["up"],
                cny["down"],
                cny["total_change"],
            ),
            ("A-shares", -103.0, 1, 1, -12503.0),
        )
        self.assertEqual(
            (
                usd["session"],
                usd["day_change"],
                usd["closed_on"],
                usd["next_trading_day"],
            ),
            ("Fri, Oct 16", 43.8, "Sun, Oct 18", "Mon, Oct 19"),
        )
        self.assertEqual(
            self.read("usAAPL:30", "zh-CN")["markets"][0]["session"], "10月16日 周五"
        )
        self.assertNotIn("total_change", usd)
        self.assertEqual(self.read("usAAPL:30", "zh-CN")["block"][1][0][1], "苹果")
        later = self.read("usAAPL:30", now=datetime(2026, 10, 19, 20, 30, tzinfo=UTC))
        self.assertEqual(
            later["block"][:3],
            [
                "holdings",
                [
                    [
                        "usAAPL",
                        "Apple Inc.",
                        DAY,
                        30,
                        344.9,
                        343.46,
                        None,
                        "USD",
                        0.0,
                        0.0,
                        False,
                    ]
                ],
                None,
            ],
        )
        self.assertEqual(later["block"][3][0], ["us.INX", DAY, 7700.0, 7676.0])

    def test_each_market_compares_with_its_benchmark_on_the_same_session(self):
        cny, usd = self.read("sh600519:100, usAAPL:30")["markets"]
        self.assertEqual(
            (cny["benchmark"], usd["benchmark"]),
            (
                {"index": "CSI 300", "day_percent": -0.5},
                {"index": "S&P 500", "day_percent": 1.0},
            ),
        )
        self.assertEqual(
            self.read("usAAPL:30", "zh-CN")["markets"][0]["benchmark"]["index"],
            ui.text("S&P 500", lang="zh-CN"),
        )
        # Only the markets the user holds get indices.
        self.assertEqual(
            [row[0] for row in self.read("sh600519:100, sz000001:2000")["block"][3]],
            ["sh000001", "sh000300", "sz399006"],
        )
        # A suspended holding reports an older session than its index; the comparison would mix days.
        self.assertNotIn("benchmark", self.read("sz000002:1000")["markets"][0])

    def test_a_failed_index_read_keeps_the_holdings(self):
        def failing(url, cache=None, encoding="utf-8"):
            if url.startswith(stocks.KLINE + "sh000300"):
                raise stocks.StockError("HTTP 503")
            return fake_tencent(url, cache, encoding)

        with patch.object(stocks, "request", failing):
            result = self.read("sh600519:100")
        self.assertEqual(len(result["block"]), 2)
        self.assertNotIn("benchmark", result["markets"][0])

    def test_summaries_guards_zero_previous_close_and_zero_benchmark_previous(self):
        rows = [
            [
                "usAAPL",
                "Apple",
                "2026-10-23",
                10,
                150.0,
                0.0,
                None,
                "USD",
                0.0,
                0.0,
                False,
            ]
        ]
        overview = [[stocks.BENCHMARKS["USD"], "2026-10-23", 5000.0, 0.0]]
        markets = stocks.summaries(rows, language="en", overview=overview)
        self.assertEqual(len(markets), 1)
        self.assertEqual(markets[0]["day_percent"], 0.0)
        self.assertNotIn("benchmark", markets[0])

    def test_closed_markets_name_the_next_trading_day_when_the_calendar_knows_it(self):
        def closed(day, *rows_at, hour=14):
            rows = [
                ["sh600519", "贵州茅台", last, 100, 1.0, 1.0, None, currency]
                for currency, last in rows_at
            ]
            return stocks.closed_markets(
                rows, datetime.fromisoformat(day).replace(hour=hour, tzinfo=UTC)
            )

        # Saturday night in Shanghai: A-shares rest until Monday; Friday's New York session just ended and is news.
        self.assertEqual(
            closed("2026-10-24", ("CNY", "2026-10-23"), ("USD", "2026-10-23")),
            {"CNY": {"closed": "2026-10-24", "next": "2026-10-26"}},
        )
        # National Day week, and New Year's Eve before 2027's calendar is announced.
        self.assertEqual(
            closed("2026-10-03", ("CNY", "2026-09-30")),
            {"CNY": {"closed": "2026-10-03", "next": "2026-10-08"}},
        )
        self.assertEqual(
            closed("2027-01-01", ("CNY", "2026-12-31")),
            {"CNY": {"closed": "2027-01-01", "next": None}},
        )
        # Thanksgiving in New York; a listed trading day without a bar is late data, not a closed market.
        self.assertEqual(
            closed("2026-11-26", ("USD", "2026-11-25"), hour=22),
            {"USD": {"closed": "2026-11-26", "next": "2026-11-27"}},
        )
        self.assertEqual(closed("2026-10-22", ("CNY", "2026-10-21")), {})
        with patch.object(stocks, "request", side_effect=stocks.StockError("HTTP 503")):
            self.assertEqual(
                closed("2026-10-24", ("CNY", "2026-10-23")),
                {"CNY": {"closed": "2026-10-24", "next": None}},
            )

    def test_us_holidays_follow_the_nyse_rules(self):
        self.assertEqual(
            sorted(day.isoformat() for day in stocks.us_holidays(2026)),
            [
                "2026-01-01",
                "2026-01-19",
                "2026-02-16",
                "2026-04-03",
                "2026-05-25",
                "2026-06-19",
                "2026-07-03",
                "2026-09-07",
                "2026-11-26",
                "2026-12-25",
            ],
        )
        # Saturday holidays move to Friday, except a Saturday New Year's Day.
        self.assertEqual(
            {day.isoformat() for day in stocks.us_holidays(2027)}
            - {day.isoformat() for day in stocks.us_holidays(2028)},
            {
                "2027-01-01",
                "2027-01-18",
                "2027-02-15",
                "2027-03-26",
                "2027-05-31",
                "2027-06-18",
                "2027-07-05",
                "2027-09-06",
                "2027-11-25",
                "2027-12-24",
            },
        )
        self.assertNotIn(
            date(2027, 12, 31), stocks.us_holidays(2027) | stocks.us_holidays(2028)
        )

    def test_closed_markets_lead_with_their_status_and_fold_their_holdings(self):
        row = [
            "sh600519",
            "贵州茅台",
            "2026-10-23",
            100,
            1324.97,
            1329.0,
            1450,
            "CNY",
            0.0,
            0.0,
            False,
        ]
        us = [
            "usAAPL",
            "Apple Inc.",
            "2026-10-23",
            30,
            344.9,
            343.46,
            None,
            "USD",
            0.0,
            0.0,
            False,
        ]
        block = [
            "holdings",
            [row, us],
            {"CNY": {"closed": "2026-10-24", "next": "2026-10-26"}},
        ]
        native.validate(
            {
                "v": 2,
                "greeting": "Hi.",
                "opening": "Tonight.",
                "sections": [["stocks", [block]]],
            }
        )
        from goodmorning.web import ui_json

        rendered = ui_json._holdings_block(block, "2026-10-24")
        markets = {m["currency"]: m for m in rendered["markets"]}
        self.assertEqual(
            markets["CNY"]["closed"],
            {
                "closed_date": "2026-10-24",
                "closed_today": True,
                "next_trading_day": "2026-10-26",
            },
        )
        self.assertIsNone(markets["USD"]["closed"])
        unknown = ui_json._holdings_block(
            ["holdings", [us], {"USD": {"closed": "2026-10-25", "next": None}}],
            "2026-10-26",
        )
        self.assertEqual(
            unknown["markets"][0]["closed"],
            {
                "closed_date": "2026-10-25",
                "closed_today": False,
                "next_trading_day": None,
            },
        )
        for bad in (
            {},
            {"HKD": {"closed": "2026-10-24", "next": None}},
            {"CNY": "2026-10-26"},
            {"CNY": {"closed": "2026-10-24", "next": "Monday"}},
        ):
            with self.assertRaises(ValueError):
                native.validate(
                    {
                        "v": 2,
                        "greeting": "Hi.",
                        "opening": "Tonight.",
                        "sections": [["stocks", [["holdings", [row], bad]]]],
                    }
                )

    def test_a_stock_without_that_session_shows_no_move_and_unknown_symbols_are_named(
        self,
    ):
        result = self.read("sz000002:1000, sh600519:100, sh999999:5")
        held = {row[0]: row for row in result["block"][1]}
        self.assertEqual(held["sz000002"][2:6], ["2026-10-16", 1000, 7.0, 7.0])
        self.assertEqual(result["not_found"], ["999999"])
        from goodmorning.web import ui_json

        rendered = ui_json._holdings_block(result["block"], DAY)
        by_sym = {h["symbol"]: h for h in rendered["markets"][0]["holdings"]}
        self.assertTrue(by_sym["sz000002"]["no_trading"])
        self.assertFalse(by_sym["sh600519"]["no_trading"])

    def test_holdings_must_be_symbol_shares_and_optional_cost(self):
        self.assertEqual(
            stocks.holdings("sh600519:100:1650.5@2026-10-19, usBRK.B:2.5"),
            {"sh600519": (100, 1650.5, "2026-10-19"), "usBRK.B": (2.5, None, None)},
        )
        for bad in (
            "",
            "600519:100",
            "sh600519",
            "sh600519:0",
            "sh600519:100:x",
            "usaapl:1",
            "sh600519:1, sh600519:2",
            "sh600519:100@2026-13-01",
            "sh600519:100@yesterday",
        ):
            with self.assertRaisesRegex(stocks.StockError, "invalid_settings"):
                stocks.holdings(bad)

    def test_cash_dividends_since_the_stated_date_count_toward_the_total(self):
        rows = {
            row[0]: row
            for row in self.read(
                "sh601628:300:36.15@2026-10-15, usMSFT:15:400@2026-10-14"
            )["block"][1]
        }
        # The full name replaces the ex-dividend marker; tonight's ¥0.358 counts, the 15 October one predates the stated date.
        self.assertEqual(rows["sh601628"][1], "中国人寿")
        self.assertEqual(rows["sh601628"][8:], [0.358, 0.358, True])
        self.assertEqual(rows["usMSFT"][8:], [0.83, 0.0, False])
        from goodmorning.web import ui_json

        rendered = ui_json._holdings_block(["holdings", [rows["sh601628"]]], DAY)
        h = rendered["markets"][0]["holdings"][0]
        self.assertAlmostEqual(
            h["total_gain"], -417.60, places=2
        )  # (34.40 − 36.15 + 0.358) × 300
        self.assertEqual(h["dividends_counted"], 0.358)
        self.assertEqual(h["dividend_today"], 0.358)
        self.assertTrue(h["shares_may_have_changed"])
        # Undated holdings count nothing, flag only tonight's action, and still name it.
        undated = self.read("sh601628:300:36.15")["block"][1][0]
        self.assertEqual(undated[8:], [0.0, 0.358, False])
        undated_h = ui_json._holdings_block(["holdings", [undated]], DAY)["markets"][0][
            "holdings"
        ][0]
        self.assertEqual(undated_h["dividends_counted"], 0.0)
        self.assertEqual(undated_h["dividend_today"], 0.358)
        self.assertFalse(undated_h["shares_may_have_changed"])

    def test_check_dates_undated_entries_in_the_users_timezone(self):
        (self.root / "profile.md").write_text("timezone: Asia/Shanghai\n")
        clock = type(
            "Clock",
            (datetime,),
            {
                "now": staticmethod(
                    lambda tz=None: NIGHT.replace(hour=17).astimezone(tz)
                )
            },
        )
        with patch.object(stocks, "datetime", clock), patch("builtins.print") as shown:
            stocks.main(
                [
                    "--secretary-dir",
                    str(self.root),
                    "--check",
                    "sh600519:100:1450@2026-09-01, usAAPL:30, sh999999:1",
                ]
            )
        result = json.loads(shown.call_args.args[0])
        # 17:00 UTC is already the next day in Shanghai; the saved date stays, the unknown code is left out.
        self.assertEqual(
            result["save"], "sh600519:100:1450@2026-09-01, usAAPL:30@2026-10-20"
        )
        self.assertEqual(result["not_found"], ["999999"])

    def test_briefings_saved_before_dividends_still_render(self):
        row = ["sh600519", "贵州茅台", DAY, 100, 1324.97, 1329.0, 1450, "CNY"]
        native.validate(
            {
                "v": 2,
                "greeting": "Hi.",
                "opening": "Tonight.",
                "sections": [["stocks", [["holdings", [row]]]]],
            }
        )
        from goodmorning.web import ui_json

        rendered = ui_json._holdings_block(["holdings", [row]], DAY)
        self.assertAlmostEqual(
            rendered["markets"][0]["total_gain"], -12503.00, places=2
        )
        for bad in (row + [0.1], row + [0.1, 0.0, "yes"], row + [-1, 0.0, False]):
            with self.assertRaises(ValueError):
                native.validate(
                    {
                        "v": 2,
                        "greeting": "Hi.",
                        "opening": "Tonight.",
                        "sections": [["stocks", [["holdings", [bad]]]]],
                    }
                )

    def test_each_market_shows_its_indices_under_its_totals_and_validates(self):
        rows = self.read("sh600519:100, usAAPL:30")["block"][1]
        document = {
            "v": 2,
            "greeting": "Hi.",
            "opening": "Tonight.",
            "sections": [["stocks", [["holdings", rows, None, OVERVIEW]]]],
        }
        native.validate(document)
        from goodmorning.web import ui_json

        rendered = ui_json._holdings_block(["holdings", rows, None, OVERVIEW], DAY)
        self.assertEqual([m["currency"] for m in rendered["markets"]], ["CNY", "USD"])
        cn, us = rendered["markets"]
        self.assertEqual(len(cn["indices"]) + len(us["indices"]), 6)
        self.assertEqual(cn["indices"][0]["name"], "SSE Composite")
        self.assertAlmostEqual(cn["indices"][0]["close"], 3618.00, places=2)
        self.assertAlmostEqual(cn["indices"][0]["change_pct"], 0.50, places=2)
        self.assertEqual(us["indices"][0]["name"], "S&P 500")
        # Apple's Friday session matches the US indices; an index from another session is left out rather than compared.
        stale = [OVERVIEW[0][:1] + ["2026-10-16"] + OVERVIEW[0][2:]] + OVERVIEW[1:3]
        self.assertEqual(
            len(
                ui_json._holdings_block(["holdings", rows[:1], None, stale], DAY)[
                    "markets"
                ][0]["indices"]
            ),
            2,
        )
        for bad in (
            [None, OVERVIEW[:1] * 2],
            [None, [["sh600519", DAY, 1.0, 1.0]]],
            [None, [OVERVIEW[0][:3]]],
            [None, [OVERVIEW[0][:2] + [0, 1.0]]],
            [None, []],
            [{}, OVERVIEW],
            [None],
        ):
            with self.assertRaises(ValueError):
                native.validate(
                    {**document, "sections": [["stocks", [["holdings", rows, *bad]]]]}
                )

    def test_search_keeps_stocks_and_funds_but_not_indexes(self):
        self.assertEqual(
            stocks.search("x"),
            [
                {"symbol": "sh600519", "name": "贵州茅台"},
                {"symbol": "usBRK.B", "name": "Berkshire"},
            ],
        )

    def test_holding_blocks_stay_in_their_section_and_render_totals(self):
        rows = self.read("sh600519:100:1450, sz000001:2000, usAAPL:30:180")["block"][1]
        document = {
            "v": 2,
            "greeting": "Hi.",
            "opening": "Tonight.",
            "sections": [["stocks", [["holdings", rows]], "A calm day."]],
        }
        native.validate(document)
        row = rows[0]
        for bad in (
            [["games", [["holdings", rows]]]],
            [["stocks", [["list", ["x"]]]]],
            [["stocks", [["holdings", [row[:3] + ["100"] + row[4:]]]]]],
            [["stocks", [["holdings", [row[:7] + ["HKD"]]]]]],
            [["stocks", [["holdings", [["hk00700"] + row[1:]]]]]],
        ):
            with self.assertRaises(ValueError):
                native.validate({**document, "sections": bad})
        from goodmorning.web import ui_json

        rendered = ui_json._holdings_block(["holdings", rows], DAY)
        self.assertEqual([m["currency"] for m in rendered["markets"]], ["CNY", "USD"])
        cn, us = rendered["markets"]
        self.assertAlmostEqual(
            cn["day_change"], -103.00, places=2
        )  # A-share day total: +300 on Ping An, −403 on Moutai.
        self.assertAlmostEqual(cn["total_gain"], -12503.00, places=2)
        self.assertEqual(cn["costed_count"], 1)
        self.assertAlmostEqual(us["day_change"], 43.80, places=2)
        self.assertEqual(ui.text("Stocks", lang="zh-CN"), "持仓盈亏")


class EveningSectionTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        env = patch.dict(os.environ, {}, clear=True)
        env.start()
        self.addCleanup(env.stop)
        offline_provider_reads(self)
        request = patch.object(stocks, "request", fake_tencent)
        request.start()
        self.addCleanup(request.stop)
        clock = patch.object(
            stocks,
            "datetime",
            type("Clock", (datetime,), {"now": staticmethod(lambda tz=None: NIGHT)}),
        )
        clock.start()
        self.addCleanup(clock.stop)
        (self.root / "profile.md").write_text(
            "city: Shanghai, CN\ntimezone: Asia/Shanghai\nnews_country: CN\nsecretary_language: English\n"
            'stock_report: "true"\nstock_holdings: "sh600519:100:1450, usAAPL:30"\n'
        )
        initialize(self.root)
        (self.root / "daily").mkdir()

    def job(self):
        app = BrowserApp(self.root, now=lambda: NIGHT, preflight=True)
        job = {
            "id": "c" * 32,
            "date": DAY,
            "kind": "gn",
            "state": "preflight",
            "session": "ses_test",
        }
        app.jobs[DAY + ".gn"] = job
        app.save_jobs()
        preflight(self.root, job)
        answer(self.root, job, {"details": "No updates today"})
        job["state"] = "running"
        app.jobs[DAY + ".gn"] = job
        app.save_jobs()
        return job

    def step(self, action, payload=None):
        return act(self.root, "c" * 32, "ses_test", action, payload)

    def test_section_is_last_copied_unchanged_and_never_skipped(self):
        self.job()
        self.step("init", {})
        plan = json.loads(
            (self.root / "browser-jobs" / ("c" * 32 + ".preview.json")).read_text()
        )["plan"]
        self.assertEqual(plan[-1], ["stocks", "Stocks"])
        self.step(
            "publish",
            {
                "position": 1,
                "section": [
                    "weather",
                    [["p", "Tomorrow’s weather is unavailable."]],
                    "",
                    "Weather tomorrow",
                ],
            },
        )
        result = self.step(
            "publish",
            {
                "position": 2,
                "section": ["schedule", [["p", "No saved appointments tomorrow."]]],
            },
        )
        self.assertEqual(result["next"]["action"], "finish")
        self.assertEqual(
            [entry["section"] for entry in result["auto_published"]], ["stocks"]
        )
        self.assertEqual(
            self.step(
                "finish", {"greeting": "Evening.", "opening": "Tonight’s review."}
            )["saved"],
            True,
        )
        saved = json.loads((self.root / "daily" / (DAY + ".gn.json")).read_text())
        block = saved["sections"][-1][1][0]
        self.assertEqual([row[2] for row in block[1]], [DAY, "2026-10-16"])
        # New York's Sunday never traded; dropping that fact would present Friday's move as news.
        self.assertEqual(block[2], {"USD": {"closed": "2026-10-18", "next": DAY}})

    def test_stocks_with_not_found_hands_to_model_and_enforces_exact_block(self):
        self.job()
        self.step("init", {})
        self.step(
            "publish",
            {
                "position": 1,
                "section": [
                    "weather",
                    [["p", "Tomorrow’s weather is unavailable."]],
                    "",
                    "Weather tomorrow",
                ],
            },
        )
        real = __import__(
            "goodmorning.briefings.briefing_job", fromlist=["run_reads"]
        ).run_reads

        def with_not_found(commands):
            results = real(commands)
            for item in results:
                if item["command"].split()[2] == "stocks" and isinstance(
                    item["output"], dict
                ):
                    item["output"] = {**item["output"], "not_found": ["UNKNOWN"]}
            return results

        with patch(
            "goodmorning.briefings.briefing_job.run_reads", side_effect=with_not_found
        ):
            result = self.step(
                "publish",
                {
                    "position": 2,
                    "section": ["schedule", [["p", "No saved appointments tomorrow."]]],
                },
            )
        self.assertEqual(result["next"]["section"], ["stocks", "Stocks"])
        block = result["next"]["results"][0]["output"]["block"]
        with self.assertRaisesRegex(ValueError, "do not skip"):
            self.step("skip", {"position": 5})
        edited = [
            "holdings",
            [block[1][0][:4] + [9999.0] + block[1][0][5:], block[1][1]],
        ]
        with self.assertRaisesRegex(ValueError, "copied unchanged"):
            self.step(
                "publish", {"position": 5, "section": ["stocks", [edited], "Up!"]}
            )
        with self.assertRaisesRegex(ValueError, "closed-market"):
            self.step(
                "publish", {"position": 5, "section": ["stocks", [block[:2]], "Up!"]}
            )
        with self.assertRaisesRegex(ValueError, "market overview"):
            self.step(
                "publish", {"position": 5, "section": ["stocks", [block[:3]], "Up!"]}
            )
        self.step(
            "publish",
            {
                "position": 5,
                "section": ["stocks", [block, ["p", "UNKNOWN could not be found."]]],
            },
        )
        self.assertEqual(
            self.step(
                "finish", {"greeting": "Evening.", "opening": "Tonight’s review."}
            )["saved"],
            True,
        )

    def test_section_is_absent_unless_turned_on(self):
        (self.root / "profile.md").write_text(
            (self.root / "profile.md")
            .read_text()
            .replace('stock_report: "true"', 'stock_report: "false"')
        )
        self.job()
        self.step("init", {})
        plan = json.loads(
            (self.root / "browser-jobs" / ("c" * 32 + ".preview.json")).read_text()
        )["plan"]
        self.assertNotIn("stocks", [tag for tag, _ in plan])


if __name__ == "__main__":
    unittest.main()
