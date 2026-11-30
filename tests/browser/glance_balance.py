"""The Glance page with real-length content (#426): news stories readable in a half-width column, the two columns
ending together on wide screens, toggles that count what they hide, the reader's own toggles kept, and the server's
default without JavaScript. Synthetic accounts cover every section an edition can hold, empty to very long.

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


# Each column's bottom, every visible news title's width in a two-column grid, and what the toggles say against
# what they hide.
STATE = """() => {
    const grid = document.querySelector('.glance-grid'), cols = [...grid.querySelectorAll(':scope > .glance-col')];
    const bottoms = cols.map(col => col.getBoundingClientRect().bottom);
    const titles = [...document.querySelectorAll('.glance-col .news-preview .story:not([hidden]) .s-head')].map(h => h.getBoundingClientRect().width);
    const news = document.querySelector('[data-news]');
    const preview = news ? [...news.querySelectorAll('.news-preview > .story')] : [];
    const summary = news?.querySelector('.news-all > summary .when-closed')?.textContent || '';
    const groups = [...document.querySelectorAll('details.task-project')].map(group => [
        Number(group.querySelector('.project-count').textContent), group.querySelectorAll('.task-card').length, group.open]);
    const phone_titles = [...document.querySelectorAll('.story:not([hidden]) .s-head')].filter(h => h.offsetParent).map(h => h.getBoundingClientRect().width);
    return {bottoms, titles, phone_titles, total: preview.length, hidden: preview.filter(s => s.hidden).length, summary,
        complete: news?.classList.contains('complete') ?? null, groups,
        heights: [...document.querySelectorAll('.glance-strips .briefing-section')].map(s => s.getBoundingClientRect().height)};
}"""


def check(page, where, failures):
    state = page.evaluate(STATE)
    if (
        len(state["bottoms"]) == 2
        and abs(state["bottoms"][0] - state["bottoms"][1]) > 120
    ):
        failures.append(
            f"{where}: column bottoms {state['bottoms']} differ by more than 120 px"
        )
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


def even_after_resize(page, url, failures):
    """Resizing re-balances without a reload; the reader's own toggles and focus survive it."""
    page.set_viewport_size({"width": 1440, "height": 900})
    page.goto(url)
    for width in (1100, 1280):
        page.set_viewport_size({"width": width, "height": 900})
        page.wait_for_timeout(100)
        check(page, f"owner resized to {width}px", failures)
    # The reader closes a group, then opens every story: balancing would open the group again to match.
    page.locator("details.task-project[open] > summary").first.click()
    page.locator(".news-all > summary").click()
    for width in (1440, 1000, 1280):
        page.set_viewport_size({"width": width, "height": 900})
        page.wait_for_timeout(100)
    kept = page.evaluate("""() => [document.querySelector('.news-all').open, document.querySelector('.news-all > summary').getAttribute('aria-expanded'),
        document.activeElement === document.querySelector('.news-all > summary'), document.querySelector('details.task-project').open]""")
    if kept != [True, "true", True, False]:
        failures.append(
            f"owner: after resizing, Show all open / aria-expanded / focus / closed group: {kept}"
        )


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
    page.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("artifacts", type=Path)
    parser.add_argument("--screens", type=Path, help="save page screenshots here")
    parser.add_argument("--only", nargs="*", default=list(SCENARIOS))
    args = parser.parse_args()
    args.artifacts.mkdir(parents=True, exist_ok=True)
    failures, table = [], []
    with tempfile.TemporaryDirectory(
        dir=TEMP_ROOT, prefix="gm-glance-balance-"
    ) as folder:
        runtime = Path(folder)
        server = start_server(fixture(runtime))
        write_images(runtime, 24)
        base = f"http://127.0.0.1:{server.server_port}/"
        try:
            with sync_playwright() as playwright:
                browser = playwright.chromium.launch()
                page = browser.new_page(reduced_motion="reduce")
                for name in args.only:
                    kind = install(runtime, name)
                    for width in (1440, 1280, 390):
                        page.set_viewport_size({"width": width, "height": 900})
                        page.goto(base + kind)
                        page.evaluate("document.fonts.ready")
                        page.wait_for_timeout(150)
                        where = f"{name} {width}px"
                        if width > 900:
                            state = check(page, where, failures)
                        else:
                            state = page.evaluate(STATE)
                            if narrow := [
                                round(w) for w in state["phone_titles"] if w < 200
                            ]:
                                failures.append(
                                    f"{where}: news titles only {narrow} px wide"
                                )
                        table.append(
                            (
                                name,
                                width,
                                [round(b) for b in state["bottoms"]],
                                state["hidden"],
                                [g[2] for g in state["groups"]],
                            )
                        )
                        if args.screens:
                            args.screens.mkdir(parents=True, exist_ok=True)
                            page.screenshot(
                                path=args.screens / f"{name}-{width}.png",
                                full_page=True,
                            )
                if "owner" in args.only:
                    kind = install(runtime, "owner")
                    even_after_resize(page, base + kind, failures)
                    without_script(browser, base + kind, failures)
                browser.close()
        finally:
            server.shutdown()
    for row in table:
        print(*row)
    for failure in failures:
        print("FAIL", failure)
    print("PASS" if not failures else f"FAIL {len(failures)} rows")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
