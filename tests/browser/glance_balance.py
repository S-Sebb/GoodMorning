"""The Glance page with real-length content (#426): news stories readable in a half-width column, the two columns
ending together on wide screens, toggles that count what they hide, the reader's own toggles kept, and the server's
default without JavaScript. Synthetic accounts cover every section an edition can hold, empty to very long.

The layout is placed once, before it shows (#428): toggles change only their own section, late images move nothing, and
only a resize that changes the layout places it again. Show all reveals the rest of the stories in place, Hide scrolls
back by exactly what it removed, and the category buttons change only the list below them (#430). The app card is last
in the page, wide, in every state.

python tests/browser/glance_balance.py /ABS/PRIVATE/DIR [--screens DIR] [--only NAME...]
Uses the README demo's server and clock with synthetic documents; no network or model calls.
"""

import argparse
import hashlib
import io
import json
import os
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "tests"), str(ROOT / "tests" / "browser")]
from readme_demo import DAY, fixture
from support import TEMP_ROOT, start_server

from goodmorning.briefings.briefing_document import encode, source_path, validate

TOMORROW, LATER = "2026-10-14", "2026-10-15"

HEADLINES = [
    (
        "ai",
        None,
        "Rocket, an Indian rival to Lovable and Replit, is shutting down after failing to find a business model",
    ),
    (
        "world",
        None,
        "Rodrigo Duterte's ICC trial opens over 'war on drugs' killings as families of victims gather outside",
    ),
    (
        "national",
        "CN",
        "Taiwan's KMT faces a reckoning after local election setbacks leave its leadership under pressure",
    ),
    (
        "national",
        "GB",
        "Thames Water creditors offer the UK government a 'golden share' in a last-ditch rescue plan",
    ),
    (
        "ai",
        None,
        "Open-weights reasoning models close the gap with frontier systems on maths and coding benchmarks",
    ),
    (
        "world",
        None,
        "Climate negotiators agree a draft text on adaptation finance after talks run two days past deadline",
    ),
    (
        "national",
        "CN",
        "Shenzhen opens its first fully driverless metro line, cutting cross-city commutes by twenty minutes",
    ),
    (
        "ai",
        None,
        "European regulators publish the first detailed guidance on general-purpose AI model transparency",
    ),
    (
        "world",
        None,
        "Floods in southern Brazil force thousands from their homes as rivers rise to their highest in decades",
    ),
    (
        "world",
        None,
        "Global shipping rates fall for a third month as new container capacity outpaces demand from retailers",
    ),
    (
        "ai",
        None,
        "A hospital study finds AI scribes save doctors an hour a day but miss details in complex consultations",
    ),
    (
        "world",
        None,
        "Scientists map the deepest coral reef yet found, thriving at depths once thought too dark for life",
    ),
]
SUMMARY = (
    "The story in brief: what happened, who is affected and what comes next, in two or three plain sentences so the "
    "reader can decide whether to open the full article."
)


def image(seed, size):
    """A synthetic photo-like preview: a soft sky over a darker band with a few shapes."""
    width, height = size
    picture = Image.new("RGB", size)
    draw = ImageDraw.Draw(picture)
    top, bottom = (
        [(seed * 53 + k * 71) % 200 + 40 for k in range(3)],
        [(seed * 29 + k * 47) % 120 + 20 for k in range(3)],
    )
    for y in range(height):
        t = y / height
        draw.line(
            [(0, y), (width, y)],
            fill=tuple(int(a + (b - a) * t) for a, b in zip(top, bottom)),
        )
    for k in range(4):
        x, y, r = (
            (seed * 97 + k * 131) % width,
            height // 2 + (seed * 13 + k * 37) % (height // 2),
            20 + (k * 17 + seed) % 50,
        )
        draw.ellipse(
            [x - r, y - r, x + r, y + r], fill=tuple((c + 90 * k) % 255 for c in bottom)
        )
    out = io.BytesIO()
    picture.save(out, "WEBP", quality=70)
    return out.getvalue()


def news_section(count, zh=False):
    picks = (HEADLINES * 2)[:count]
    groups = {}
    for n, (category, flag, headline) in enumerate(picks):
        if zh:
            headline = ZH_HEADLINES[n % len(ZH_HEADLINES)]
        groups.setdefault((category, flag), []).append(
            [
                headline,
                ZH_SUMMARY if zh else SUMMARY,
                [[f"Source {n % 4 + 1}", f"https://example.com/news/{n}"]],
            ]
        )
    blocks = [
        ["news", category, stories] + ([flag] if flag else [])
        for (category, flag), stories in groups.items()
    ]
    return ["news", blocks, "", "News — as of 07:12"]


def write_images(runtime, count):
    cache = runtime / "browser-images" / DAY
    cache.mkdir(parents=True, exist_ok=True)
    manifest = {}
    for n in range(count):
        data = image(n, [(640, 360), (360, 480), (480, 480)][n % 3])
        digest = hashlib.sha256(data).hexdigest()
        (cache / (digest + ".webp")).write_bytes(data)
        manifest[f"https://example.com/news/{n}"] = {
            "status": "cached",
            "file": digest + ".webp",
            "sha256": digest,
            "alt": "Synthetic preview",
        }
    (cache / "manifest.json").write_text(json.dumps(manifest))


def ids(prefix, n):
    return prefix + hashlib.sha256(f"{prefix}{n}".encode()).hexdigest()[:16]


PROJECTS = {
    "CriticalCellSegment": [
        "Explain why small methods like StarDist stay fast and competitive on crowded tissue sections",
        "Sort the ideas and write up the CriticalCellSegment paper's introduction and related work",
        "Diagnose why big foundation models underperform after their training runs finish early",
    ],
    "MRHarmon": [
        "Draft the outline of a convincing MRHarmon paper with the three strongest experiments",
        "Improve scanner-difference harmonization for real-world contrast differences between sites",
        "Add varied external test cases for verification, including the two new hospital cohorts",
    ],
    "ST-Morph": [
        "Re-run the spatial transcriptomics morphing baseline with the corrected slide registration",
        "Write the figure legends for the morphology panels and check every scale bar",
        "Ask the imaging core for the missing slides from the October batch",
    ],
    "Thesis": [
        "Merge supervisor comments into chapter three and resolve the open questions on methods",
        "Rebuild the bibliography so every citation key matches the shared reference library",
        "Plan the timeline for the remaining two chapters and the submission paperwork",
    ],
    "Lab admin": [
        "Renew the cluster storage allocation before the quota resets at the end of the month",
        "Book the shared microscope for the two calibration sessions next week",
        "Update the onboarding notes for the new students joining in January",
    ],
}


def tasks_section(today, groups, zh=False, tag="tasks"):
    rows = [
        [ids("task_", n), 1, "", DAY, "open", title, detail]
        for n, (title, detail) in enumerate(
            [
                (
                    "Prepare for Programming 2 lab",
                    "Preparation for BIOE50010 - Programming 2, 1 day(s) before",
                ),
                (
                    "Reply to the ethics committee about the consent form changes",
                    "They asked for the revised wording by Friday",
                ),
                ("Send the poster draft to Sam for a last read", ""),
            ][:today]
        )
    ]
    for g, (project, titles) in enumerate(list(PROJECTS.items())[:groups]):
        for k, title in enumerate(titles):
            title = ZH_TASKS[(g * 3 + k) % len(ZH_TASKS)] if zh else title
            rows.append(
                [
                    ids("task_", 100 + g * 10 + k),
                    1,
                    "",
                    "",
                    "open",
                    title,
                    f"Project: {project} · Soft target: 2026-12-31",
                ]
            )
    if zh:
        rows[:today] = [
            row[:5] + [ZH_TASKS[-1 - n], "实验课前一天准备"]
            for n, row in enumerate(rows[:today])
        ]
    return [tag, [["actions", rows]]]


def schedule_section(events, zh=False):
    if not events:
        words = (
            "日程里没有保存的安排（Europe/London）。"
            if zh
            else "No saved appointments for Tue, Oct 13 (Europe/London)."
        )
        return ["schedule", [["p", words]]]
    pool = [
        (
            DAY,
            "09:30–10:00",
            "Team check-in",
            "Studio 2",
            "Bring the outline and one open question.",
        ),
        (
            DAY,
            "13:00–14:00",
            "Lunch seminar: imaging at scale",
            "Lecture theatre B",
            "",
        ),
        (
            DAY,
            "16:30–17:15",
            "Supervisor meeting",
            "Room 4.12",
            "Share the new harmonization results.",
        ),
        (
            TOMORROW,
            "10:00–11:00",
            "Design review",
            "Library",
            "Bring the two draft layouts.",
        ),
        (TOMORROW, "14:30–15:30", "Planning workshop", "Studio 1", ""),
        (LATER, "All day", "Dentist", "Town Clinic", "Bring the referral."),
    ]
    rows = [[ids("", n), 1, *event] for n, event in enumerate(pool[:events])]
    if zh:
        rows = [
            row[:4] + ["组会", "二号工作室", "带上提纲和一个问题。"] for row in rows
        ]
    return ["schedule", [["events", rows]]]


def reminders_section(count, zh=False):
    pool = [
        (
            "Renew your library card",
            "It expires on Friday; renewing online takes two minutes.",
        ),
        (
            "Your calendar added a workshop that overlaps the design review",
            "Planning workshop 14:30–15:30 tomorrow",
        ),
        (
            "Council tax payment is due on the 20th",
            "The direct debit is not set up for this account",
        ),
        (
            "Submit the conference travel claim",
            "Receipts are in the shared folder; the deadline is next Wednesday",
        ),
        ("Pick up the repaired bike", "The shop closes at 18:00 today"),
        ("Book the flu jab", "The pharmacy has slots this week"),
    ]
    # The first is an inbox entry, which carries a Review with your secretary link.
    rows = [
        [ids("ib_" if n == 0 else "", 50 + n), 1, *item]
        for n, item in enumerate(pool[:count])
    ]
    if zh:
        rows = [
            row[:2] + ["续办图书证", "周五到期，网上续办只要两分钟。"] for row in rows
        ]
    return ["attention", [["decisions", rows]]]


def frame(dry=True, start=DAY + "T06:00", past=4):
    """Hourly frame; dry with the night before sunrise (the owner's chart), or the demo's afternoon rain."""
    if dry:
        temps = [11, 10, 10, 9, 9, 9, 8, 8, 8, 8, 8, 8, 8, 9, 10, 11, 12, 12]
        rain = [0] * 18
        return {
            "start": "2026-10-12T18:00",
            "past": 4,
            "hours": [[t, r, 40] for t, r in zip(temps, rain)],
            "sun": [["sunrise", 13.7]],
            "night": [[0, 13.7]],
            "snow": False,
            "as_of": {"forecast": ["22:40", False], "air": ["22:40", False]},
            "links": {
                "forecast": "https://example.com/forecast",
                "air": "https://example.com/air",
            },
        }
    temps = [11, 11, 12, 13, 14, 15, 16, 17, 18, 18, 17, 16, 15, 14, 14, 13, 13, 12]
    rain = [5, 5, 5, 10, 10, 15, 20, 30, 45, 65, 70, 60, 40, 25, 15, 10, 5, 5]
    return {
        "start": start,
        "past": past,
        "hours": [[t, r, 30] for t, r in zip(temps, rain)],
        "sun": [["sunrise", 1.3], ["sunset", 12.2]],
        "night": [[0, 1.3], [12.2, 18]],
        "snow": False,
        "as_of": {"forecast": ["07:05", False], "air": ["07:00", False]},
        "links": {
            "forecast": "https://example.com/forecast",
            "air": "https://example.com/air",
        },
    }


def weather_section(dry=True, zh=False):
    wear = (
        "天有点凉，穿件外套会舒服些。"
        if zh
        else "It is cool out, so a jacket will keep you comfortable."
    )
    return [
        "weather",
        [
            [
                "weather",
                [
                    ["temperature", "12°C (8–12°C)", wear],
                    ["precipitation", "0% – Dry", "Dry all day."],
                    ["air", "40 – good", "Fine."],
                ],
                frame(dry),
            ]
        ],
    ]


def outlook_section():
    evening = frame(dry=False, start=TOMORROW + "T06:00", past=0)
    return [
        "weather",
        [
            [
                "outlook",
                9,
                14,
                "cloud",
                ["dry"],
                "cooler",
                None,
                [["light-jacket"]],
                evening,
            ]
        ],
        "",
        "Weather tomorrow",
    ]


def anime_section():
    rows = [
        [
            "anilist:1001",
            "Frieren: Beyond Journey's End",
            "",
            "29",
            "Crunchyroll",
            "",
            "2026-10-13T01:30",
            "",
        ],
        [
            "anilist:1002",
            "The Apothecary Diaries",
            "",
            "41",
            "Netflix",
            "",
            "2026-10-12T17:00",
            "",
        ],
        [
            "anilist:1003",
            "Dungeon Meshi",
            "",
            "27",
            "Netflix",
            "",
            "2026-10-12T15:00",
            "",
        ],
    ]
    return ["anime", [["episodes", rows]]]


def games_section():
    rows = [
        ["steam:1145360", "Hades", 70, "£5.99", "£19.99", "2026-10-20T18:00", ""],
        [
            "steam:413150",
            "Stardew Valley",
            40,
            "£6.59",
            "£10.99",
            "2026-10-20T18:00",
            "",
        ],
        ["steam:1086940", "Baldur's Gate 3", 25, "£37.49", "£49.99", "", ""],
    ]
    return ["games", [["deals", rows]]]


def stocks_section():
    rows = [
        ["usAAPL", "Apple Inc.", DAY, 30, 232.4, 229.9, 180, "USD", 0.0, 0.0, False],
        [
            "usVOO",
            "Vanguard S&P 500 ETF",
            DAY,
            12,
            548.2,
            551.0,
            None,
            "USD",
            0.0,
            0.0,
            False,
        ],
        [
            "sh600519",
            "Kweichow Moutai",
            DAY,
            100,
            1462.0,
            1450.5,
            1400,
            "CNY",
            0.0,
            0.0,
            False,
        ],
    ]
    return ["stocks", [["holdings", rows]], "A quiet day, slightly up overall."]


def today_section():
    rows = [
        [
            ids("task_", 300),
            1,
            "",
            DAY,
            "done",
            "Collect the library books",
            "Done before lunch",
        ],
        [
            ids("task_", 301),
            1,
            "",
            DAY,
            "partial",
            "Draft the methods",
            "The first baseline is written up; the second comparison is still open.",
        ],
        [
            ids("task_", 302),
            1,
            "",
            DAY,
            "open",
            "Prepare the comparison figure",
            "The first layout is ready; check the axis labels.",
        ],
    ]
    return ["today", [["actions", rows]]]


ZH_HEADLINES = [
    "国产开源推理大模型在数学和编程基准上追平前沿系统，研究团队同时公开了训练数据配比与评测细节",
    "台风逼近华南沿海，广东多地停课停工，气象部门提醒市民远离海边并提前做好防风准备",
    "深圳首条全自动驾驶地铁线开通运营，跨城通勤时间缩短约二十分钟，首日客流超出预期",
    "欧洲监管机构发布通用人工智能模型透明度的首份详细指引，企业需在明年前完成合规披露",
    "全球集装箱运价连续第三个月下跌，新增运力超过零售商需求，航运公司开始削减部分航线",
]
ZH_SUMMARY = "简要说明发生了什么、影响到谁以及接下来会怎样，用两三句平实的话帮你决定要不要点开全文。"
ZH_TASKS = [
    "解释为什么像 StarDist 这样的小方法在密集组织切片上依然又快又有竞争力",
    "整理思路并写好 CriticalCellSegment 论文的引言和相关工作部分",
    "排查大型基础模型在训练提前结束后表现变差的原因",
    "列出 MRHarmon 论文的提纲，挑出最有说服力的三组实验",
    "改进扫描仪差异的协调方法，处理不同站点之间真实的对比度差异",
    "补充多样的外部测试样例用于验证，包括两个新的医院队列",
    "用修正后的切片配准重新跑空间转录组形态学基线",
    "给形态学面板写图注并检查每一个比例尺",
    "向成像平台要十月批次缺少的切片",
    "为编程二实验课做准备",
]

# name: (kind, language, greeting, sections, news images)
SCENARIOS = {
    "owner": (
        "gm",
        "en",
        "No appointments saved, cool and dry",
        lambda: [
            weather_section(),
            schedule_section(0),
            tasks_section(1, 3),
            news_section(10),
        ],
    ),
    "typical": (
        "gm",
        "en",
        "Team check-in at 09:30, rain from 15:00",
        lambda: [
            weather_section(False),
            schedule_section(3),
            reminders_section(2),
            tasks_section(2, 2),
            news_section(8),
        ],
    ),
    "minimal": (
        "gm",
        "en",
        "A quiet day, cool and dry",
        lambda: [weather_section(), tasks_section(2, 0)],
    ),
    "heavy": (
        "gm",
        "en",
        "Three meetings today and rain from 15:00",
        lambda: [
            weather_section(False),
            schedule_section(6),
            reminders_section(4),
            tasks_section(3, 5),
            news_section(10),
            anime_section(),
            games_section(),
        ],
    ),
    "evening": (
        "gn",
        "en",
        "Design review and workshop overlap at 14:30",
        lambda: [
            today_section(),
            schedule_section(2),
            tasks_section(0, 3),
            outlook_section(),
            stocks_section(),
            news_section(6),
        ],
    ),
    "no-news": (
        "gm",
        "en",
        "Team check-in at 09:30, rain from 15:00",
        lambda: [
            weather_section(False),
            schedule_section(2),
            reminders_section(1),
            tasks_section(2, 4),
        ],
    ),
    "no-weather": (
        "gm",
        "en",
        "Team check-in at 09:30 and a long list",
        lambda: [schedule_section(3), tasks_section(1, 3), news_section(10)],
    ),
    "long-tasks": (
        "gm",
        "en",
        "No appointments saved, cool and dry",
        lambda: [
            weather_section(),
            schedule_section(0),
            tasks_section(3, 5),
            news_section(3),
        ],
    ),
    "long-news": (
        "gm",
        "en",
        "Team check-in at 09:30, cool and dry",
        lambda: [
            weather_section(),
            schedule_section(1),
            tasks_section(1, 0),
            news_section(10),
        ],
    ),
    "many-reminders": (
        "gm",
        "en",
        "No appointments, six things to remember",
        lambda: [
            weather_section(),
            schedule_section(0),
            reminders_section(6),
            tasks_section(1, 2),
            news_section(6),
        ],
    ),
    "busy-tasks": (
        "gm",
        "en",
        "Team check-in at 09:30, full project backlog",
        lambda: [
            weather_section(dry=False),
            schedule_section(1),
            reminders_section(1),
            tasks_section(3, 5),
            news_section(8),
        ],
    ),
    "zh": (
        "gm",
        "zh-CN",
        "今天没有安排，天气凉爽干燥",
        lambda: [
            weather_section(zh=True),
            schedule_section(0, zh=True),
            tasks_section(1, 3, zh=True),
            news_section(10, zh=True),
        ],
    ),
}


def install(runtime, name):
    kind, language, greeting, sections = SCENARIOS[name]
    document = {
        "v": 2,
        "lang": language,
        "greeting": greeting,
        "opening": "早上好。"
        if language != "en"
        else "Good evening, Alex."
        if kind == "gn"
        else "Good morning, Alex.",
        "sections": sections(),
    }
    validate(document)
    path = source_path(runtime, DAY, kind)
    path.write_text(encode(document))
    # A new modification time for each install, so the server never serves a cached page from an earlier one.
    install.stamp = getattr(install, "stamp", path.stat().st_mtime_ns) + 10**9
    os.utime(path, ns=(install.stamp, install.stamp))
    (runtime / "website-language.json").write_text(json.dumps({"language": language}))
    return kind


# Each paired row's column bottoms, weather 3-up KPI row check, full-width News/Weather checks, and toggles.
STATE = r"""() => {
    const grid = document.querySelector('.glance-grid');
    const gridW = grid ? grid.getBoundingClientRect().width : 0;
    const rows = [...grid.querySelectorAll(':scope > .glance-row')].map(row => {
        const cols = [...row.querySelectorAll(':scope > .glance-col')].filter(col => col.checkVisibility());
        return cols.map(col => {
            const visible = [...col.querySelectorAll('.briefing-section')].filter(s => !s.hidden);
            return visible.length ? Math.max(...visible.map(s => s.getBoundingClientRect().bottom)) : col.getBoundingClientRect().bottom;
        });
    }).filter(bottoms => bottoms.length === 2);
    const bottoms = rows[0] || [];
    const wxTiles = [...document.querySelectorAll('.wx-stats .wx-stat')];
    const wxTops = wxTiles.map(t => t.getBoundingClientRect().top);
    const wxSingleRow = wxTiles.length <= 1 || (Math.max(...wxTops) - Math.min(...wxTops) <= 2);
    const wxBigTops = wxTiles.map(t => t.querySelector('.wx-big')?.getBoundingClientRect().top).filter(v => v !== undefined);
    const wxBigAligned = wxBigTops.length <= 1 || (Math.max(...wxBigTops) - Math.min(...wxBigTops) <= 2);
    const wxBrokenLabels = [...document.querySelectorAll('.wx-label bdi')].filter(bdi => {
        const text = bdi.textContent.trim();
        if (!text || /\s/.test(text)) return false;
        const range = document.createRange();
        range.selectNodeContents(bdi);
        return range.getClientRects().length > 1;
    }).map(bdi => bdi.textContent.trim());
    const wxWear = document.querySelector('.weather .wx-wear');
    const wxWearFont = wxWear ? parseFloat(getComputedStyle(wxWear).fontSize) : 0;
    const dealIssues = [...document.querySelectorAll('.deal-card')].flatMap(card => {
        const box = card.getBoundingClientRect();
        const issues = [];
        const cover = card.querySelector('.deal-cover')?.getBoundingClientRect();
        const copy = card.querySelector('.deal-copy')?.getBoundingClientRect();
        if (cover && copy && cover.left < copy.right - 1 && copy.left < cover.right - 1 && cover.top < copy.bottom - 1 && copy.top < cover.bottom - 1) {
            issues.push('cover overlaps copy');
        }
        for (const el of card.querySelectorAll('.deal-ends, .deal-name, .deal-line')) {
            const eb = el.getBoundingClientRect();
            if (eb.right > box.right + 1 || el.scrollWidth > el.clientWidth + 1) {
                issues.push('clipped ' + el.className);
            }
        }
        return issues;
    });
    const wxSec = document.querySelector('.briefing-section.weather');
    const wxFullWidth = !wxSec || Math.abs(wxSec.getBoundingClientRect().width - gridW) <= 2;
    const newsSec = document.querySelector('.briefing-section.news');
    const newsFullWidth = !newsSec || Math.abs(newsSec.getBoundingClientRect().width - gridW) <= 2;
    const overflow = document.documentElement.scrollWidth > innerWidth + 1;
    const titles = [...document.querySelectorAll('.news-preview .story:not([hidden]) .s-head')].filter(h => h.offsetParent).map(h => h.getBoundingClientRect().width);
    const news = document.querySelector('[data-news]');
    const preview = news ? [...news.querySelectorAll('.news-preview > .story')] : [];
    const summary = news?.querySelector('.news-all > summary .when-closed')?.textContent || '';
    const groups = [...document.querySelectorAll('details.task-project')].map(group => [
        Number(group.querySelector('.project-count').textContent), group.querySelectorAll('.task-card').length, group.open]);
    const slack = [...grid.querySelectorAll(':scope > .glance-row > .glance-col')].filter(col => col.checkVisibility()).map(col => {
        const visible = [...col.querySelectorAll('.briefing-section')].filter(s => !s.hidden);
        const last = visible.at(-1);
        const body = last?.querySelector(':scope > .section-body');
        if (!last || !body || !body.lastElementChild) return 0;
        return Math.max(0, Math.round(last.getBoundingClientRect().bottom - body.lastElementChild.getBoundingClientRect().bottom));
    });
    const smallTargets = [...document.querySelectorAll('.wx-source')].filter(a => {
        const box = a.getBoundingClientRect();
        return box.width < 23.5 || box.height < 23.5;
    }).map(a => { const box = a.getBoundingClientRect(); return [Math.round(box.width), Math.round(box.height)]; });
    return {rows, bottoms, slack, smallTargets, wxSingleRow, wxBigAligned, wxBrokenLabels, wxWearFont, dealIssues, wxTileCount: wxTiles.length, wxFullWidth, newsFullWidth, overflow,
        titles, phone_titles: titles, total: preview.length, hidden: preview.filter(s => s.hidden).length, summary,
        complete: news?.classList.contains('complete') ?? null, groups,
        heights: [...document.querySelectorAll('.glance-strips .briefing-section')].map(s => s.getBoundingClientRect().height)};
}"""


def check(page, where, failures, *, check_slack=True):
    state = page.evaluate(STATE)
    for idx, row_bottoms in enumerate(state["rows"]):
        if abs(row_bottoms[0] - row_bottoms[1]) > 2:
            failures.append(
                f"{where}: paired row {idx} bottoms {row_bottoms} differ by more than 2 px"
            )
    if check_slack and (huge_slack := [s for s in state["slack"] if s > 450]):
        failures.append(
            f"{where}: stretched card has excessive empty interior slack {huge_slack} px"
        )
    if state["smallTargets"]:
        failures.append(
            f"{where}: weather source links smaller than 24x24px: {state['smallTargets']}"
        )
    if not state["wxSingleRow"]:
        failures.append(
            f"{where}: weather KPIs ({state['wxTileCount']}) wrapped onto multiple rows"
        )
    if not state["wxBigAligned"]:
        failures.append(f"{where}: weather KPI values are not vertically aligned")
    if state["wxBrokenLabels"]:
        failures.append(
            f"{where}: weather KPI single-word labels split mid-word: {state['wxBrokenLabels']}"
        )
    if state["wxWearFont"] > 14.5:
        failures.append(
            f"{where}: weather clothing strip font size {state['wxWearFont']}px exceeds 14.5px"
        )
    if state["dealIssues"]:
        failures.append(f"{where}: game sales card issues: {state['dealIssues']}")
    if not state["wxFullWidth"]:
        failures.append(f"{where}: weather band is not full width")
    if not state["newsFullWidth"]:
        failures.append(f"{where}: news band is not full width")
    if state["overflow"]:
        failures.append(f"{where}: horizontal overflow")
    if narrow := [round(w) for w in state["titles"] if w < 240]:
        failures.append(f"{where}: news titles only {narrow} px wide")
    if (
        state["total"]
        and state["summary"]
        and f" {state['total']} " not in state["summary"]
    ):
        failures.append(f"{where}: {state['summary']!r} for {state['total']} stories")
    if state["complete"] is not None and state["complete"] != (state["hidden"] == 0):
        failures.append(
            f"{where}: Show all {'hidden' if state['complete'] else 'shown'} with {state['hidden']} stories hidden"
        )
    for count, cards, _ in state["groups"]:
        if count != cards:
            failures.append(f"{where}: a task group says {count} but holds {cards}")
    if tall := [round(h) for h in state["heights"] if h > 90]:
        failures.append(f"{where}: strips {tall} px tall")
    return state


# Every section's part of the grid, what it shows and where it is on the page.
LAYOUT = """() => {
    const grid = document.querySelector('.glance-grid');
    const rows = [...grid.querySelectorAll(':scope > .glance-row')];
    return [...grid.querySelectorAll('.briefing-section')].map(section => {
        const part = section.closest('.glance-col, .glance-band, .glance-strips');
        const where = part.matches('.glance-col')
            ? 'row ' + rows.indexOf(part.parentElement) + ' column ' + [...part.parentElement.querySelectorAll(':scope > .glance-col')].indexOf(part)
            : part.matches('.glance-band') ? 'band' : 'strips';
        const box = section.getBoundingClientRect();
        return {id: section.id, where, top: box.top + scrollY, left: box.left, name: section.querySelector('.section-name')?.textContent.trim(),
            items: section.querySelectorAll('.news-preview > .story:not([hidden])').length + ' stories, groups '
                + [...section.querySelectorAll('details.task-project')].map(group => group.open ? 1 : 0).join('')};
    });
}"""


def load(page, url):
    page.goto(url)
    page.evaluate("document.fonts.ready")


def placement(layout):
    return {section["id"]: (section["where"], section["items"]) for section in layout}


# Each toggle in the order a reader might use them, and whether the page may scroll: only Hide takes away content above
# its control. Show all's control moves down below the stories it reveals (news_toggle checks those).
TOGGLES = [
    ("Show all", ".news-all:not([open]) > summary", None),
    ("Hide", ".news-all[open] > summary", "scrolls"),
    ("story Summary", ".news-preview .story:not([hidden]) .s-sum > summary", "still"),
    ("task group open", "details.task-project:not([open]) > summary", "still"),
    ("task group close", "details.task-project[open] > summary", "still"),
]


def no_moves_on_toggles(page, name, failures):
    """Each toggle changes only its own section: every other section keeps its part of the grid, its items and, unless
    it sits below the toggled one, its place. Hide keeps its control within 2 px on screen unless the page start stops
    it; Summary and the task groups open below their control, so the page does not scroll at all."""
    clicked = 0
    for label, selector, keeps in TOGGLES:
        target = page.evaluate(
            """selector => {
            const control = [...document.querySelectorAll(selector)].find(node => node.checkVisibility());
            if (!control) return null;
            window.toggled = control;
            scrollBy({top: control.getBoundingClientRect().top - innerHeight * .6, behavior: 'instant'});
            const box = control.getBoundingClientRect(), x = box.left + box.width / 2, y = box.top + box.height / 2;
            return {x, y, top: box.top, scroll: scrollY, section: control.closest('.briefing-section').id,
                covered: !control.contains(document.elementFromPoint(x, y))};
        }""",
            selector,
        )
        if not target:
            continue
        clicked += 1
        before = {section["id"]: section for section in page.evaluate(LAYOUT)}
        if target["covered"]:
            page.evaluate("window.toggled.click()")
        else:
            page.mouse.click(target["x"], target["y"])
        page.wait_for_timeout(150)
        after = {section["id"]: section for section in page.evaluate(LAYOUT)}
        anchor, scroll = page.evaluate(
            "[window.toggled.getBoundingClientRect().top, scrollY]"
        )
        where = f"{name} 1440px, {label}"
        if keeps == "still" and (
            abs(anchor - target["top"]) > 1 or scroll != target["scroll"]
        ):
            failures.append(
                f"{where}: the control moved {round(anchor - target['top'])} px on screen, the page scrolled "
                f"{round(scroll - target['scroll'])} px"
            )
        if keeps == "scrolls" and abs(anchor - target["top"]) > 2 and scroll > 0:
            failures.append(
                f"{where}: the control moved {round(anchor - target['top'])} px on screen"
            )
        toggled = before[target["section"]]
        for key, old in before.items():
            new = after.get(key)
            if key == toggled["id"]:
                continue
            if not new or (old["where"], old["items"]) != (new["where"], new["items"]):
                failures.append(
                    f"{where}: {key} went from {old['where']}, {old['items']} to "
                    f"{new and (new['where'], new['items'])}"
                )
                continue
            below = old["top"] > toggled["top"]
            shift = max(abs(new["top"] - old["top"]), abs(new["left"] - old["left"]))
            if not below and shift > 0.5:
                failures.append(f"{where}: {key} moved {round(shift)} px")
        # Every paired desktop row stays flush at 0px bottom diff after toggling News or Tasks (#455).
        check(page, where, failures, check_slack=False)
    return clicked


# The News list as the reader sees it: every story drawn, its top and bottom on screen, and the toggle.
NEWS = """() => {
    const news = document.querySelector('[data-news]'), toggle = news.querySelector('.news-all > summary');
    const box = node => node.getBoundingClientRect();
    const stories = [...news.querySelectorAll('.story')].filter(story => story.checkVisibility());
    return {stories: stories.map(story => [story.querySelector('.s-head').textContent, box(story).top, box(story).bottom]),
        total: news.querySelectorAll('.news-preview > .story').length,
        toggle: toggle.checkVisibility() ? box(toggle).top : null, label: toggle.innerText.trim(),
        expanded: toggle.getAttribute('aria-expanded'), focused: document.activeElement === toggle,
        chips: news.querySelector('.filters') && box(news.querySelector('.filters')).top,
        body: document.body.children.length, scroll: scrollY, end: document.documentElement.scrollHeight - innerHeight};
}"""


# The last News control matching a selector, scrolled to `place`: a fraction of the window height, or the page end.
PLACE = """([selector, place]) => {
    const control = window.clicked = [...document.querySelectorAll(selector)].findLast(node => node.checkVisibility());
    if (place === 'end') scrollTo({top: document.documentElement.scrollHeight, behavior: 'instant'});
    else scrollBy({top: control.getBoundingClientRect().top - innerHeight * place, behavior: 'instant'});
    return control.getBoundingClientRect().top;
}"""
OPEN, CLOSE = (
    ".news-all:not([open]) > summary",
    ".news-all[open] > summary, .news-all[open] .news-hide",
)


def click_news(page):
    """Click the News control PLACE scrolled to: with the pointer when it is on screen, otherwise as a keyboard would."""
    target = page.evaluate(
        """() => {
        const box = window.clicked.getBoundingClientRect();
        return {x: box.left + box.width / 2, y: box.top + box.height / 2, inside: box.top >= 0 && box.bottom <= innerHeight};
    }"""
    )
    if target["inside"]:
        page.mouse.click(target["x"], target["y"])
    else:
        page.evaluate("window.clicked.click()")
    page.wait_for_timeout(150)


def news_toggle(page, url, where, failures):
    """Show all and Hide (#430): Show all reveals the rest after the stories shown, which stay put, and its one toggle
    moves to the end; Hide scrolls up by exactly what it took away, so its toggle stays under the pointer; a category
    button changes the list below the buttons only. Toggles count what they show or hide, and nothing adds space."""
    load(page, url)
    first = page.evaluate(NEWS)
    preview, total = len(first["stories"]), first["total"]
    shown_all, hide = f"Show all {total} stories", f"Hide {total - preview} stories"
    if (first["label"], first["expanded"]) != (shown_all, "false"):
        failures.append(
            f"{where}: closed toggle {first['expanded']} {first['label']!r}"
        )
    for place in (0.15, 0.5, "end"):
        load(page, url)
        page.evaluate(PLACE, [OPEN, place])
        before = page.evaluate(NEWS)
        click_news(page)
        after = page.evaluate(NEWS)
        at = f"{where}, Show all at {place}"
        moved = [
            f"{title[:24]!r} {'gone' if new is None else f'{round(new[0] - old[0])} px'}"
            for title, *old in before["stories"]
            for new in [next((s[1:] for s in after["stories"] if s[0] == title), None)]
            if new is None or abs(new[0] - old[0]) > 1
        ]
        if moved:
            failures.append(f"{at}: stories moved on screen: {', '.join(moved[:3])}")
        if len(after["stories"]) != total or (
            after["toggle"] is not None
            and after["toggle"] < max(s[2] for s in after["stories"])
        ):
            failures.append(
                f"{at}: {len(after['stories'])} of {total} stories, toggle at {after['toggle'] and round(after['toggle'])} "
                f"above the last story's end"
            )
        if (after["label"], after["expanded"]) != (hide, "true"):
            failures.append(f"{at}: open toggle {after['expanded']} {after['label']!r}")
        if after["body"] != before["body"]:
            failures.append(
                f"{at}: the page gained {after['body'] - before['body']} elements"
            )
    for place in (0.5, "end"):
        load(page, url)
        page.evaluate(PLACE, [OPEN, 0.15])
        click_news(page)
        top = page.evaluate(PLACE, [CLOSE, place])
        before = page.evaluate(NEWS)
        click_news(page)
        after = page.evaluate(NEWS)
        at = f"{where}, Hide at {place}"
        if after["toggle"] is None or (
            abs(after["toggle"] - top) > 2 and after["scroll"] > 0
        ):
            failures.append(
                f"{at}: the toggle moved {after['toggle'] and round(after['toggle'] - top)} px on screen"
            )
        if [s[0] for s in after["stories"]] != [s[0] for s in first["stories"]]:
            failures.append(
                f"{at}: {len(after['stories'])} stories left, not the first {preview}"
            )
        if (after["label"], after["expanded"], after["focused"]) != (
            shown_all,
            "false",
            True,
        ):
            failures.append(
                f"{at}: toggle {after['expanded']} {after['label']!r}, focused {after['focused']}"
            )
        if after["body"] != before["body"]:
            failures.append(
                f"{at}: the page gained {after['body'] - before['body']} elements"
            )
    if first["chips"] is None:
        return
    chips = page.evaluate(
        "[...document.querySelectorAll('[data-news] .filters button')].map(button => Number(button.querySelector('i').textContent))"
    )
    # Halfway down the page the buttons stay put. At its very end a shorter list makes the page shorter: the browser
    # then scrolls up by what it lost, and nothing is added to hold the page.
    for start in ("middle", "end"):
        load(page, url)
        page.evaluate(
            "middle => scrollTo({top: (document.documentElement.scrollHeight - innerHeight) * (middle ? .5 : 1), behavior: 'instant'})",
            start == "middle",
        )
        for index in [*range(1, len(chips)), 0]:
            before = page.evaluate(NEWS)
            page.evaluate(
                "index => window.clicked = document.querySelectorAll('[data-news] .filters button')[index]",
                index,
            )
            click_news(page)
            after = page.evaluate(NEWS)
            count, at = chips[index], f"{where}, filter {index} at the {start}"
            clamped = start == "end" and after["scroll"] >= after["end"] - 1
            if abs(after["chips"] - before["chips"]) > 1 and not clamped:
                failures.append(
                    f"{at}: the buttons moved {round(after['chips'] - before['chips'])} px on screen"
                )
            if after["body"] != before["body"]:
                failures.append(
                    f"{at}: the page gained {after['body'] - before['body']} elements"
                )
            more = count > preview
            if (
                len(after["stories"]) != min(count, preview)
                or (after["toggle"] is not None) != more
            ):
                failures.append(
                    f"{at}: {len(after['stories'])} of {count} stories with the toggle "
                    f"{'shown' if after['toggle'] is not None else 'hidden'}, {preview} at first"
                )
            elif more and (after["label"], after["expanded"]) != (
                f"Show all {count} stories",
                "false",
            ):
                failures.append(
                    f"{at}: closed toggle {after['expanded']} {after['label']!r}"
                )


# Records every drawn frame's section boxes and visible items while the grid is visible.
FRAMES = """window.frames_seen = new Set();
const sample = () => {
    const grid = document.querySelector('.glance-grid');
    if (grid && getComputedStyle(grid).visibility === 'visible') window.frames_seen.add([...grid.querySelectorAll('.briefing-section')].map(section => {
        const box = section.getBoundingClientRect();
        return [section.id, Math.round(box.left), Math.round(box.top + scrollY), Math.round(box.height)].join(' ');
    }).join() + ' stories ' + grid.querySelectorAll('.story:not([hidden])').length);
    requestAnimationFrame(sample);
};
requestAnimationFrame(sample);"""


def no_moves_after_reveal(browser, url, name, failures):
    """With every image held back until after the reveal, no drawn frame shows the sections anywhere else."""
    page = browser.new_page(
        reduced_motion="reduce", viewport={"width": 1440, "height": 900}
    )
    held = []
    page.route(
        "**/*",
        lambda route: (
            held.append(route)
            if route.request.resource_type == "image"
            else route.continue_()
        ),
    )
    page.add_init_script(FRAMES)
    page.goto(url, wait_until="domcontentloaded")
    page.wait_for_load_state("domcontentloaded")
    page.wait_for_timeout(300)
    for route in held:
        route.continue_()
    page.wait_for_load_state("load")
    page.wait_for_timeout(300)
    frames = page.evaluate("[...window.frames_seen]")
    if len(frames) != 1:
        failures.append(
            f"{name} 1440px: {len(frames)} different layouts drawn after the reveal ({len(held)} images held)"
        )
    page.close()


def resize_moves(page, url, name, failures):
    """Deterministic Bento Bands never move DOM sections across resizes and stay flush at every desktop width (#455)."""
    page.set_viewport_size({"width": 1440, "height": 900})
    load(page, url)
    first = placement(page.evaluate(LAYOUT))
    for width in (1420, 1120, 1024, 800, 1440):
        page.set_viewport_size({"width": width, "height": 900})
        page.wait_for_timeout(100)
        if placement(page.evaluate(LAYOUT)) != first:
            failures.append(f"{name}: resizing to {width}px changed section placement")
        if width > 900:
            check(page, f"{name} resized to {width}px", failures)
    return False


def even_after_resize(page, url, failures):
    """Resizing across breakpoints keeps Bento Band alignment and preserves reader toggles and focus."""
    page.set_viewport_size({"width": 1440, "height": 900})
    load(page, url)
    for width in (1120, 1024, 1280):
        page.set_viewport_size({"width": width, "height": 900})
        page.wait_for_timeout(150)
        check(page, f"owner resized to {width}px", failures)
    # The reader closes a group, then opens every story; resizing across breakpoints preserves both and focus.
    page.locator("details.task-project[open] > summary").first.click()
    page.locator(".news-all > summary").click()
    for width in (1440, 800, 1280):
        page.set_viewport_size({"width": width, "height": 900})
        page.wait_for_timeout(150)
    kept = page.evaluate("""() => [document.querySelector('.news-all').open, document.querySelector('.news-all > summary').getAttribute('aria-expanded'),
        document.activeElement === document.querySelector('.news-all > summary'), document.querySelector('details.task-project').open]""")
    if kept != [True, "true", True, False]:
        failures.append(
            f"owner: after resizing, Show all open / aria-expanded / focus / closed group: {kept}"
        )


# The app card, shown as on the hosted site: last in the page and as wide as the sections, or at least 600 px.
CARD = """() => {
    const card = document.querySelector('.app-card'), main = document.querySelector('main');
    if (!card) return null;
    card.hidden = false;
    const box = card.getBoundingClientRect(), content = main.querySelector('article').getBoundingClientRect().width;
    const lowest = Math.max(...[...main.querySelectorAll('*')].filter(node => !card.contains(node) && node.checkVisibility()
        && getComputedStyle(node).position !== 'fixed').map(node => node.getBoundingClientRect().bottom));
    return {width: box.width, content, above: lowest <= box.top + 1,
        last: [...main.children].filter(node => node.checkVisibility()).at(-1) === card};
}"""


def card_last(page, where, failures):
    card = page.evaluate(CARD)
    if not card:
        failures.append(f"{where}: no app card")
    elif not (card["above"] and card["last"]):
        failures.append(f"{where}: the app card is not last in the page ({card})")
    elif card["width"] < min(600, card["content"] - 1) or (
        card["content"] < 600 and card["width"] < card["content"] - 1
    ):
        failures.append(
            f"{where}: the app card is {round(card['width'])} px wide of {round(card['content'])}"
        )


def placeholder_grid(page, kind, where, width, failures):
    """While awaiting or generating, placeholder Bento Bands end flush on desktop with no empty cells and match
    the finished briefing's band/row arrangement; narrow screens stack in rank order without overlap (#439, #455)."""
    info = page.evaluate("""() => {
        const grid = document.querySelector('.glance-grid');
        if (!grid) return null;
        const tagOf = s => [...s.classList].find(c => !['briefing-section', 'is-working', 'is-waiting', 'is-stopped', 'is-current', 'arriving'].includes(c) && !c.startsWith('rank-'));
        const tags = nodes => [...nodes].filter(s => !s.hidden).map(tagOf);
        const bands = [...grid.children].map(child => {
            if (child.classList.contains('glance-row')) {
                const cols = [...child.querySelectorAll(':scope > .glance-col')].map(col => tags(col.querySelectorAll('.briefing-section')));
                return ['row', cols];
            }
            if (child.classList.contains('glance-band')) return ['band', tags(child.querySelectorAll('.briefing-section'))];
            if (child.classList.contains('glance-strips')) return ['strips', tags(child.querySelectorAll('.briefing-section'))];
            return null;
        }).filter(Boolean);
        const rows = [...grid.querySelectorAll(':scope > .glance-row')].map(row =>
            [...row.querySelectorAll(':scope > .glance-col')].filter(col => col.checkVisibility()).map(col => {
                const visible = [...col.querySelectorAll('.briefing-section')].filter(s => !s.hidden);
                return visible.length ? Math.max(...visible.map(s => s.getBoundingClientRect().bottom)) : col.getBoundingClientRect().bottom;
            })
        );
        const all = [...grid.querySelectorAll('.briefing-section')].filter(s => !s.hidden).map(s => {
            const box = s.getBoundingClientRect();
            const rank = Number((s.className.match(/\\brank-(\\d+)\\b/) || [, 6])[1]);
            return {id: s.id, rank, top: box.top + scrollY, bottom: box.bottom + scrollY, width: box.width};
        });
        return { bands, rows, all };
    }""")
    if not info:
        failures.append(f"{where}: no placeholder grid")
        return None
    if width > 900:
        for row_bottoms in info["rows"]:
            if len(row_bottoms) == 2 and abs(row_bottoms[0] - row_bottoms[1]) > 2:
                failures.append(
                    f"{where}: placeholder row bottoms {row_bottoms} differ by more than 2 px"
                )
        expected = (
            [
                ["band", ["weather"]],
                ["row", [["tasks"], ["schedule", "attention"]]],
                ["band", ["news"]],
            ]
            if kind == "gm"
            else [
                ["band", ["weather"]],
                ["row", [["today", "schedule"], ["tasks", "attention"]]],
            ]
        )
        if info["bands"] != expected:
            failures.append(
                f"{where}: placeholder arrangement {info['bands']} != expected {expected}"
            )
    else:
        ordered = sorted(info["all"], key=lambda item: item["top"])
        ranks = [item["rank"] for item in ordered]
        if ranks != sorted(ranks):
            failures.append(f"{where}: narrow placeholder ranks out of order {ranks}")
        for prev, nxt in zip(ordered, ordered[1:]):
            if prev["bottom"] > nxt["top"] + 1:
                failures.append(
                    f"{where}: narrow placeholders overlap ({prev['id']} and {nxt['id']})"
                )
    return info


def card_while_prepared(browser, app, runtime, url, screens, failures):
    """Before generation starts and before the first section arrives, zero section cards show and the app
    card stays last (#445). Once section 1 arrives, the balanced placeholder grid reveals smoothly in place
    with no empty cells (#439), and finishing transitions in place without reloading (#446)."""
    from goodmorning.briefings.briefing_stream import DEFAULT_PLANS, publish

    original_control = app.chamber.control
    busy = {"flag": True}

    def controlled(action, **body):
        if action == "session.status":
            return {"sessionStatus": {"type": "busy" if busy["flag"] else "idle"}}
        return original_control(action, **body)

    app.chamber.control = controlled
    try:
        for kind in ("gm", "gn"):
            busy["flag"] = True
            source_path(runtime, DAY, kind).unlink(missing_ok=True)
            app.jobs.pop(DAY + "." + kind, None)
            app.save_jobs()

            # 1. Not generated: no section cards rendered, mobile Sections hidden, app card last.
            for width in (1480, 1440, 390):
                page = browser.new_page(
                    reduced_motion="reduce",
                    viewport={"width": width, "height": 900},
                )
                errors = []
                page.on("pageerror", lambda err, errors=errors: errors.append(str(err)))
                page.goto(url + kind)
                page.locator("#generate").wait_for(state="visible")
                where = f"{kind} not generated {width}px"
                if page.locator(".briefing-section").count() != 0:
                    failures.append(f"{where}: section cards shown before generation")
                if page.locator("#mobile-sections").is_visible():
                    failures.append(f"{where}: mobile Sections button visible")
                if not page.locator(".plan-chips").is_visible():
                    failures.append(f"{where}: plan chips hidden")
                card_last(page, where, failures)
                if screens and width in (1480, 390):
                    page.screenshot(
                        path=screens / f"not-generated-{kind}-{width}.png",
                        full_page=True,
                    )
                if errors:
                    failures.append(f"{where}: page errors {errors}")
                page.close()

            # 2. Generating (resolved == 0): still zero section cards, chip 1 highlighted.
            live_pages = {}
            for width in (1480, 1440, 390):
                page = browser.new_page(
                    reduced_motion="reduce",
                    viewport={"width": width, "height": 900},
                )
                errors = []
                page.on("pageerror", lambda err, errors=errors: errors.append(str(err)))
                page.goto(url + kind)
                if width == 1480:
                    page.locator("#generate").click()
                page.locator("#generation").wait_for(state="visible")
                page.locator(".plan-chips li.is-working").wait_for(
                    state="visible", timeout=5000
                )
                where = f"{kind} generating {width}px"
                if page.locator(".briefing-section").count() != 0:
                    failures.append(
                        f"{where}: section cards shown before first ready section"
                    )
                if page.locator("#mobile-sections").is_visible():
                    failures.append(f"{where}: mobile Sections button visible")
                card_last(page, where, failures)
                if screens and width in (1480, 390):
                    page.screenshot(
                        path=screens / f"generating-{kind}-{width}.png",
                        full_page=True,
                    )
                page.evaluate("window.__noReload = 'alive'")
                hero_y = page.locator(".hero-stage").bounding_box()["y"]
                live_pages[width] = (page, errors, hero_y)

            # 3. First section arrives: balanced grid reveals smoothly in place without reload or top jump.
            job_id = app.jobs[DAY + "." + kind]["id"]
            first_doc = {
                "v": 2,
                "lang": "en",
                "greeting": "No appointments saved, cool and dry"
                if kind == "gm"
                else "Design review and workshop overlap at 14:30",
                "opening": "Good morning, Alex."
                if kind == "gm"
                else "Good evening, Alex.",
                "sections": [],
            }
            publish(runtime, job_id, first_doc, DEFAULT_PLANS[kind])
            first_doc = {
                **first_doc,
                "sections": [
                    weather_section()
                    if kind == "gm"
                    else [
                        "today",
                        [
                            [
                                "p",
                                "Two tasks wrapped up before dinner: the library books are collected and the first baseline for the methods section is written.",
                            ],
                            [
                                "p",
                                "The second comparison and the axis-label check on the comparison figure stay open for tomorrow morning.",
                            ],
                        ],
                    ]
                ],
            }
            publish(runtime, job_id, first_doc)

            for width in (1480, 1440, 390):
                page, errors, hero_y_before = live_pages[width]
                page.evaluate("void poll()")
                page.locator("#section-1:not([data-pending])").wait_for(
                    state="visible", timeout=5000
                )
                where = f"{kind} first-section {width}px"
                if page.evaluate("window.__noReload") != "alive":
                    failures.append(f"{where}: revealing first section reloaded page")
                hero_y_after = page.locator(".hero-stage").bounding_box()["y"]
                if abs(hero_y_after - hero_y_before) > 1:
                    failures.append(
                        f"{where}: hero jumped from {hero_y_before} to {hero_y_after}"
                    )
                if (
                    page.locator(
                        '.plan-chips li[data-section="section-2"].is-working'
                    ).count()
                    != 1
                ):
                    failures.append(
                        f"{where}: section-2 chip not marked working after section 1"
                    )
                if page.locator("#section-2.is-working").count() != 1:
                    failures.append(
                        f"{where}: section-2 card not marked working after section 1"
                    )
                if (
                    page.locator(".glance-grid").evaluate(
                        "grid => getComputedStyle(grid).animationName"
                    )
                    != "none"
                ):
                    failures.append(
                        f"{where}: reveal animation ran under reduced motion"
                    )
                placeholder_grid(page, kind, where, width, failures)
                card_last(page, where, failures)
                if screens and width in (1480, 390):
                    page.screenshot(
                        path=screens / f"first-section-{kind}-{width}.png",
                        full_page=True,
                    )
                if kind == "gm" and width == 1440:
                    # Skipping Reminders (as browser.js does for skipped sections) clears data-pending and keeps columns level.
                    page.evaluate("""() => {
                        const sec = document.querySelector('#section-5');
                        sec.hidden = true;
                        sec.removeAttribute('data-pending');
                        sec.removeAttribute('aria-busy');
                        if (sec.parentElement.classList.contains('section-entry')) sec.parentElement.hidden = true;
                        document.dispatchEvent(new Event('briefing:updated'));
                    }""")
                    bottoms = page.evaluate("""() => [...document.querySelectorAll('.glance-grid > .glance-row > .glance-col')].map(col => {
                        const visible = [...col.querySelectorAll('.briefing-section')].filter(s => !s.hidden);
                        return Math.max(...visible.map(s => s.getBoundingClientRect().bottom));
                    })""")
                    if abs(bottoms[0] - bottoms[1]) > 2:
                        failures.append(
                            f"{where} after skipping Reminders: column bottoms {bottoms} differ"
                        )
                    # Resizing across the breakpoint and back keeps balance and produces no errors.
                    page.set_viewport_size({"width": 390, "height": 900})
                    page.wait_for_timeout(350)
                    page.set_viewport_size({"width": 1440, "height": 900})
                    page.wait_for_timeout(350)
                    resized = page.evaluate("""() => [...document.querySelectorAll('.glance-grid > .glance-row > .glance-col')].map(col => {
                        const visible = [...col.querySelectorAll('.briefing-section')].filter(s => !s.hidden);
                        return Math.max(...visible.map(s => s.getBoundingClientRect().bottom));
                    })""")
                    if abs(resized[0] - resized[1]) > 2:
                        failures.append(
                            f"{where} after resize round-trip: column bottoms {resized} differ"
                        )
                    # Once remaining sections resolve, no data-pending remains, rows stay stretched, and an empty skipped band collapses.
                    resolved_check = page.evaluate("""() => {
                        const wx = document.querySelector('#section-1');
                        wx.hidden = true;
                        wx.removeAttribute('data-pending');
                        wx.removeAttribute('aria-busy');
                        if (wx.parentElement.classList.contains('section-entry')) wx.parentElement.hidden = true;
                        for (const sec of document.querySelectorAll('.briefing-section[data-pending]')) {
                            sec.removeAttribute('data-pending');
                            sec.removeAttribute('aria-busy');
                        }
                        const grid = document.querySelector('.glance-grid');
                        const row = grid.querySelector(':scope > .glance-row');
                        const band = grid.querySelector(':scope > .glance-band');
                        return {
                            pending: grid.querySelectorAll('[data-pending]').length,
                            align: getComputedStyle(row).alignItems,
                            bandDisplay: getComputedStyle(band).display,
                        };
                    }""")
                    if resolved_check != {
                        "pending": 0,
                        "align": "stretch",
                        "bandDisplay": "none",
                    }:
                        failures.append(
                            f"{where} after resolve with skipped band: {resolved_check}"
                        )
                if width == 1440:
                    if errors:
                        failures.append(f"{where}: page errors {errors}")
                    page.close()

            # 4. Finish in place without reload (#446): verify desktop 1480px and mobile 390px.
            (runtime / "browser-jobs" / (job_id + ".preview.json")).unlink(
                missing_ok=True
            )
            install(runtime, "owner" if kind == "gm" else "evening")
            busy["flag"] = False
            for width in (1480, 390):
                page, errors, _ = live_pages[width]
                mobile_picker_checked = False
                if kind == "gm" and width == 390:
                    # Open mobile Sections dialog and focus a link before finishing in place; focus stays inside the dialog.
                    page.locator("#mobile-sections").click()
                    page.locator("#mobile-section-dialog[open]").wait_for(
                        state="visible", timeout=3000
                    )
                    page.locator("#mobile-section-list a").nth(1).focus()
                    mobile_picker_checked = page.evaluate("""() => {
                        const link = document.activeElement?.closest('#mobile-section-list a');
                        return link ? { href: link.getAttribute('href'), label: link.querySelector('.nav-label')?.textContent.trim() || '' } : null;
                    }""")
                if kind == "gm" and width == 1480:
                    # A transient 503 on the finished HTML fetch keeps the streamed preview readable without reloading.
                    page.route(
                        url + kind,
                        lambda route: route.fulfill(
                            status=503, content_type="text/plain", body="busy"
                        ),
                        times=1,
                    )
                    page.evaluate("void poll()")
                    page.wait_for_timeout(150)
                    if page.evaluate("window.__noReload") != "alive":
                        failures.append(
                            f"{kind} 503 retry {width}px: transient 503 reloaded page"
                        )
                    if page.locator("#section-1:not([data-pending])").count() != 1:
                        failures.append(
                            f"{kind} 503 retry {width}px: streamed section lost on 503"
                        )
                page.evaluate("void poll()")
                page.locator(".generation-desk").wait_for(
                    state="detached", timeout=5000
                )
                where = f"{kind} finished-in-place {width}px"
                if mobile_picker_checked:
                    picker_after = page.evaluate("""() => {
                        const dialog = document.querySelector('#mobile-section-dialog');
                        const list = document.querySelector('#mobile-section-list');
                        const active = document.activeElement?.closest('#mobile-section-list a');
                        return {
                            open: Boolean(dialog?.open),
                            inList: Boolean(active && list?.contains(active)),
                            href: active?.getAttribute('href') || null,
                            label: active?.querySelector('.nav-label')?.textContent.trim() || null,
                        };
                    }""")
                    if not (
                        picker_after["open"]
                        and picker_after["inList"]
                        and (
                            picker_after["href"] == mobile_picker_checked["href"]
                            or picker_after["label"] == mobile_picker_checked["label"]
                        )
                    ):
                        failures.append(
                            f"{where}: mobile section picker focus lost ({mobile_picker_checked} -> {picker_after})"
                        )
                    page.locator("#close-sections").click()
                    page.locator("#mobile-section-dialog[open]").wait_for(
                        state="detached", timeout=3000
                    )
                if page.evaluate("window.__noReload") != "alive":
                    failures.append(f"{where}: finishing generation reloaded page")
                if page.locator(".plan-chips").count() != 0:
                    failures.append(f"{where}: plan chips remained after finish")
                if (
                    page.locator(
                        '.week-picker a[aria-current="date"].is-missing'
                    ).count()
                    != 0
                ):
                    failures.append(f"{where}: today pill still marked missing")
                if width > 900:
                    check(page, where, failures)
                card_last(page, where, failures)
                if kind == "gm" and width == 1480:
                    # Edition nav highlight slide still resolves live indices after finishing in place.
                    slide = page.evaluate("""() => {
                        sessionStorage.removeItem('goodmorning-page-bar-slide');
                        const target = document.querySelector('.edition-switch a.edition-link:not(.selected)');
                        const prevent = event => event.preventDefault();
                        document.addEventListener('click', prevent, { once: true });
                        target.click();
                        return JSON.parse(sessionStorage.getItem('goodmorning-page-bar-slide') || 'null');
                    }""")
                    if (
                        not slide
                        or slide["from"] < 0
                        or slide["to"] < 0
                        or slide["from"] == slide["to"]
                    ):
                        failures.append(
                            f"{where}: page-bar slide indices invalid after finish ({slide})"
                        )
                if screens:
                    page.screenshot(
                        path=screens / f"finished-in-place-{kind}-{width}.png",
                        full_page=True,
                    )
                if errors:
                    failures.append(f"{where}: page errors {errors}")
                page.close()

        # Verify strip promotion during preview matches finished placement (empty Schedule moves to .glance-strips
        # on arrival and stays there with zero jump on finishInPlace), plus reader News toggle/focus preservation.
        busy["flag"] = True
        source_path(runtime, DAY, "gm").unlink(missing_ok=True)
        app.jobs.pop(DAY + ".gm", None)
        app.save_jobs()
        page = browser.new_page(
            reduced_motion="reduce", viewport={"width": 1480, "height": 900}
        )
        errors = []
        page.on("pageerror", lambda err: errors.append(str(err)))
        page.goto(url + "gm")
        page.locator("#generate").click()
        page.locator("#generation").wait_for(state="visible")
        job_id = app.jobs[DAY + ".gm"]["id"]
        doc_news = {
            "v": 2,
            "lang": "en",
            "greeting": "No appointments saved, cool and dry",
            "opening": "Good morning, Alex.",
            "sections": [],
        }
        publish(
            runtime,
            job_id,
            doc_news,
            [
                ["weather", "Weather"],
                ["schedule", "Schedule"],
                ["news", "News — as of 07:12"],
            ],
        )
        doc_news = {**doc_news, "sections": [weather_section()]}
        publish(runtime, job_id, doc_news)
        doc_news = {
            **doc_news,
            "sections": [weather_section(), schedule_section(0)],
        }
        publish(runtime, job_id, doc_news)
        doc_news = {
            **doc_news,
            "sections": [weather_section(), schedule_section(0), news_section(10)],
        }
        publish(runtime, job_id, doc_news)
        page.evaluate("void poll()")
        page.locator(".news-all > summary").wait_for(state="visible", timeout=5000)
        sched_before_finish = page.evaluate("""() => {
            const strip = document.querySelector('.glance-strips .briefing-section.schedule');
            const news = document.querySelector('.briefing-section.news');
            return {
                inStrips: Boolean(strip),
                aboveNews: Boolean(strip && news && strip.getBoundingClientRect().bottom <= news.getBoundingClientRect().top + 1),
            };
        }""")
        if not sched_before_finish["inStrips"] or not sched_before_finish["aboveNews"]:
            failures.append(
                f"gm preview: 1-line empty Schedule strip placement wrong before finish: {sched_before_finish}"
            )
        page.locator(".news-all > summary").click()
        # Open the first story's summary and keep focus inside News while Weather is still visible above it.
        first_summary = page.locator(".story .s-sum > summary").first
        first_summary.click()
        news_anchor_before = page.evaluate("""() => {
            const wx = document.querySelector('.briefing-section.weather');
            const news = document.querySelector('.briefing-section.news');
            // Scroll partway into Weather so both Weather (topmost) and News (focused) are visible.
            const y = Math.max(20, Math.round(wx.getBoundingClientRect().top + scrollY + 40));
            window.scrollTo({ top: y, behavior: 'instant' });
            return {
                scrollY: window.scrollY,
                wxVisible: wx.getBoundingClientRect().bottom > 40,
                newsTop: news.getBoundingClientRect().top,
            };
        }""")
        page.evaluate("window.__noReload = 'alive'")
        (runtime / "browser-jobs" / (job_id + ".preview.json")).unlink(missing_ok=True)
        install(runtime, "owner")
        busy["flag"] = False
        page.evaluate("void poll()")
        page.locator(".generation-desk").wait_for(state="detached", timeout=5000)
        kept = page.evaluate("""() => ({
            sentinel: window.__noReload,
            allOpen: Boolean(document.querySelector('.news-all')?.open),
            storyOpen: Boolean(document.querySelector('.story .s-sum')?.open),
            focused: document.activeElement === document.querySelector('.story .s-sum > summary'),
            newsTop: document.querySelector('.briefing-section.news')?.getBoundingClientRect().top ?? null,
            scrollY: window.scrollY,
            maxScroll: document.documentElement.scrollHeight - window.innerHeight,
        })""")
        if (
            kept["sentinel"] != "alive"
            or not kept["allOpen"]
            or not kept["storyOpen"]
            or not kept["focused"]
        ):
            failures.append(f"gm finish News toggle/summary/focus preservation: {kept}")
        if (
            news_anchor_before["scrollY"] > 2
            and news_anchor_before["wxVisible"]
            and 0 < kept["scrollY"] < kept["maxScroll"] - 1
            and abs(kept["newsTop"] - news_anchor_before["newsTop"]) > 2
        ):
            failures.append(
                f"gm finish focused-section scroll anchor drifted: {news_anchor_before} -> {kept}"
            )
        if errors:
            failures.append(f"gm finish News toggle/focus errors: {errors}")
        page.close()

        # Session scope change (different signed-in account) must reload rather than import foreign HTML.
        busy["flag"] = True
        source_path(runtime, DAY, "gm").unlink(missing_ok=True)
        app.jobs.pop(DAY + ".gm", None)
        app.save_jobs()
        page = browser.new_page(
            reduced_motion="reduce", viewport={"width": 1480, "height": 900}
        )
        page.goto(url + "gm")
        page.locator("#generate").click()
        page.locator("#generation").wait_for(state="visible")
        page.evaluate("window.__noReload = 'alive'")
        install(runtime, "owner")
        busy["flag"] = False

        def foreign_scope(route):
            resp = route.fetch()
            body = resp.text().replace(
                "workspaceScope&quot;: &quot;",
                "workspaceScope&quot;: &quot;foreign-",
            )
            route.fulfill(response=resp, body=body)

        page.route(url + "gm", foreign_scope, times=1)
        with page.expect_navigation():
            page.evaluate("void poll()")
        if page.evaluate("window.__noReload") == "alive":
            failures.append("gm foreign workspaceScope did not trigger full reload")
        page.close()
    finally:
        app.chamber.control = original_control


def without_script(browser, url, failures):
    """No JavaScript: the server's default, four stories and the first two task groups open."""
    page = browser.new_page(
        java_script_enabled=False, viewport={"width": 1440, "height": 900}
    )
    page.goto(url)
    shown = page.locator(".news-preview > .story:not([hidden])").count()
    groups = page.evaluate(
        "[...document.querySelectorAll('details.task-project')].map(group => group.open)"
    )
    if shown != 4 or groups != [True, True, False]:
        failures.append(f"no JavaScript: {shown} stories and groups {groups}")
    # Show all opens the rest in place, its toggle still after the last story.
    page.locator(".news-all > summary").click()
    opened = page.evaluate("""() => {
        const stories = [...document.querySelectorAll('.news-preview > .story')].filter(story => story.checkVisibility());
        const toggle = document.querySelector('.news-all > summary');
        return [stories.length, document.querySelectorAll('.news-preview > .story').length, toggle.innerText.trim(),
            toggle.getBoundingClientRect().top >= Math.max(...stories.map(story => story.getBoundingClientRect().bottom))];
    }""")
    if opened[:1] != opened[1:2] or opened[2:] != [
        f"Hide {opened[1] - 4} stories",
        True,
    ]:
        failures.append(f"no JavaScript, Show all: {opened}")
    page.close()
    # Scripting on but briefing.js missing: the held grid still shows within its one-second cap.
    page = browser.new_page(viewport={"width": 1440, "height": 900})
    page.route("**/briefing.js", lambda route: route.fulfill(status=404))
    page.goto(url)
    page.wait_for_timeout(1500)
    if not page.locator(".glance-grid").evaluate(
        "grid => getComputedStyle(grid).visibility === 'visible'"
    ):
        failures.append("briefing.js missing: the grid stays hidden")
    page.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("artifacts", type=Path)
    parser.add_argument("--screens", type=Path, help="save page screenshots here")
    parser.add_argument("--only", nargs="*", default=list(SCENARIOS))
    args = parser.parse_args()
    args.artifacts.mkdir(parents=True, exist_ok=True)
    if args.screens:
        args.screens.mkdir(parents=True, exist_ok=True)
    checks = {
        name: []
        for name in (
            "layout",
            "toggles",
            "news toggle",
            "reveal",
            "resize",
            "app card",
            "reader toggles",
            "no JavaScript",
        )
    }
    table, replaced = [], []
    with tempfile.TemporaryDirectory(
        dir=TEMP_ROOT, prefix="gm-glance-balance-"
    ) as folder:
        runtime = Path(folder)
        app = fixture(runtime)
        server = start_server(app)
        write_images(runtime, 24)
        base = f"http://127.0.0.1:{server.server_port}/"
        try:
            with sync_playwright() as playwright:
                browser = playwright.chromium.launch()
                page = browser.new_page(reduced_motion="reduce")
                for name in args.only:
                    kind = install(runtime, name)
                    widths = (
                        (1440, 1120, 1024, 901, 390, 340)
                        if name in ("typical", "heavy")
                        else (1440, 1120, 390)
                    )
                    for width in widths:
                        page.set_viewport_size({"width": width, "height": 900})
                        load(page, base + kind)
                        where = f"{name} {width}px"
                        if width > 900:
                            state = check(page, where, checks["layout"])
                        else:
                            state = page.evaluate(STATE)
                            if not state["wxSingleRow"]:
                                checks["layout"].append(
                                    f"{where}: mobile weather KPIs ({state['wxTileCount']}) wrapped"
                                )
                            if not state["wxBigAligned"]:
                                checks["layout"].append(
                                    f"{where}: mobile weather KPI values misaligned"
                                )
                            if state["wxBrokenLabels"]:
                                checks["layout"].append(
                                    f"{where}: mobile weather KPI single-word labels split mid-word: {state['wxBrokenLabels']}"
                                )
                            if state["wxWearFont"] > 14.5:
                                checks["layout"].append(
                                    f"{where}: mobile weather clothing strip font {state['wxWearFont']}px > 14.5px"
                                )
                            if state["dealIssues"]:
                                checks["layout"].append(
                                    f"{where}: mobile game sales card issues: {state['dealIssues']}"
                                )
                            if state["overflow"]:
                                checks["layout"].append(
                                    f"{where}: mobile horizontal overflow"
                                )
                            if state["smallTargets"]:
                                checks["layout"].append(
                                    f"{where}: mobile weather source links smaller than 24x24px: {state['smallTargets']}"
                                )
                            if narrow := [
                                round(w) for w in state["phone_titles"] if w < 170
                            ]:
                                checks["layout"].append(
                                    f"{where}: news titles only {narrow} px wide"
                                )
                            picker_tops = page.evaluate("""() => [...document.querySelectorAll('#mobile-section-list a')].map(a => {
                                const sec = document.querySelector(a.getAttribute('href'));
                                return sec ? sec.offsetTop : -1;
                            })""")
                            if picker_tops != sorted(picker_tops):
                                checks["layout"].append(
                                    f"{where}: mobile section picker out of visual order {picker_tops}"
                                )
                        card_last(page, where, checks["app card"])
                        moved = [
                            f"{section['name']} in {section['where']}"
                            for section in page.evaluate(LAYOUT)
                            if section["where"] == "band below"
                            or (
                                section["where"].startswith("column")
                                and section["name"].startswith("Weather")
                            )
                        ]
                        table.append(
                            (
                                name,
                                width,
                                [round(b) for b in state["bottoms"]],
                                state["hidden"],
                                [g[2] for g in state["groups"]],
                                moved,
                            )
                        )
                        if args.screens:
                            page.screenshot(
                                path=args.screens / f"{name}-{width}.png",
                                full_page=True,
                            )
                    if name in ("owner", "long-news"):
                        for width in (1440, 1280):
                            page.set_viewport_size({"width": width, "height": 900})
                            news_toggle(
                                page,
                                base + kind,
                                f"{name} {width}px",
                                checks["news toggle"],
                            )
                    page.set_viewport_size({"width": 1440, "height": 900})
                    load(page, base + kind)
                    no_moves_on_toggles(page, name, checks["toggles"])
                    no_moves_after_reveal(browser, base + kind, name, checks["reveal"])
                    if resize_moves(page, base + kind, name, checks["resize"]):
                        replaced.append(name)
                if "owner" in args.only:
                    kind = install(runtime, "owner")
                    even_after_resize(page, base + kind, checks["reader toggles"])
                    without_script(browser, base + kind, checks["no JavaScript"])
                    card_while_prepared(
                        browser, app, runtime, base, args.screens, checks["app card"]
                    )
                browser.close()
        finally:
            server.shutdown()
    for row in table:
        print(*row)
    print("crossing the breakpoint placed again:", replaced or "no scenario moves")
    for name, failures in checks.items():
        for failure in failures:
            print("  FAIL", failure)
        print(
            f"{'PASS' if not failures else 'FAIL'} {name}"
            + (f" ({len(failures)})" if failures else "")
        )
    failed = sum(map(len, checks.values()))
    print("PASS" if not failed else f"FAIL {failed} rows")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
