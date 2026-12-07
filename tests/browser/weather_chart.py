"""The Glance weather card: the three stats fit, their labels stay readable, the chart's labels stay apart
and the stated range is the chart's own high and low, in both languages and every colour scheme. Also the
schedule's Up next badge, which reads the account's clock and survives streamed sections.

python tests/browser/weather_chart.py
Uses the README demo's fictional morning; no network or model calls.
"""

import json
import sys
import tempfile
from datetime import UTC, datetime
from itertools import pairwise
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "tests"), str(ROOT / "tests" / "browser")]
from readme_demo import DAY, fixture
from support import TEMP_ROOT, scale_text, start_server

from goodmorning.briefings.briefing_document import encode, parse, source_path

# Width and text scale; 360 px at 130% is the smallest phone with enlarged text.
SIZES = (
    (360, 1.3),
    (390, 1),
    (768, 1),
    (1024, 1),
    (1280, 1),
    (1366, 1),
    (1440, 1),
    (1920, 1),
)
SCHEMES = [
    ("gm", day)
    for day in (
        "classic",
        "warm",
        "morning-sky",
        "first-light",
        "picnic",
        "grass-block",
    )
] + [
    ("gn", night)
    for night in ("starry", "city-lights", "midnight-violet", "picnic", "grass-block")
]
# Anything spilling out of a stat tile, a tile leaving its row or covering another, and each chart label row's text boxes.
FIT = """() => [...document.querySelectorAll('.wx-stats')].flatMap(stats => {
    const tiles = [...stats.children], box = node => node.getBoundingClientRect(), row = box(stats);
    const spill = tiles.flatMap(tile => [...tile.children].filter(part => part.scrollWidth > part.clientWidth + 1
        || box(part).right > box(tile).right + 1).map(part => part.textContent));
    const out = tiles.filter(tile => box(tile).right > row.right + 1 || box(tile).left < row.left - 1).map(tile => tile.textContent);
    const covered = tiles.flatMap((a, i) => tiles.slice(i + 1).filter(b => { const p = box(a), q = box(b);
        return p.left < q.right - 1 && q.left < p.right - 1 && p.top < q.bottom - 1 && q.top < p.bottom - 1; }).map(b => a.textContent + ' / ' + b.textContent));
    return [...spill, ...out, ...covered];
})"""
ROWS = """() => [...document.querySelectorAll('.wx-chart .wx-row')].map(row => [...row.children].filter(cell => cell.textContent && getComputedStyle(cell).visibility !== 'hidden').map(cell => {
    const range = document.createRange(); range.selectNodeContents(cell);
    const box = range.getBoundingClientRect(); return [box.left, box.right, cell.textContent, box.top, box.bottom];
}))"""
RANGE = """() => {
    const plot = document.querySelector('.wx-chart.combined .wx-plot');
    const grids = [...plot.querySelectorAll('.wx-grid')];
    const ticks = ['hi', 'mid', 'lo'].map(cls => document.querySelector('.wx-yaxis .wx-ytick.' + cls));
    const [yMax, yMid, yMin] = ticks.map(node => parseFloat(node.textContent.replace('−', '-')));
    const [top, bottom] = [parseFloat(grids[0].getAttribute('y1')), parseFloat(grids[2].getAttribute('y1'))];
    const centerY = node => { const r = node.getBoundingClientRect(); return r.top + r.height / 2; };
    const tickDrift = Math.max(...ticks.map((node, i) => Math.abs(centerY(node) - centerY(grids[i]))));
    const marks = Object.fromEntries([...plot.querySelectorAll('.wx-mark')].map(mark => {
        const y = parseFloat(mark.getAttribute('d').split(' ')[1]);
        return [mark.classList[1], `${Math.round(yMax - (y - top) / (bottom - top) * (yMax - yMin))}°`];
    }));
    return [
        document.querySelector('.wx-stat.temp .wx-big').textContent,
        document.querySelector('.wx-stat.temp .wx-status').textContent,
        marks,
        [yMax, yMid, yMin],
        document.querySelector('.wx-chart.combined .wx-values') !== null,
        tickDrift,
    ];
}"""
COLUMN = """() => { const card = document.querySelector('.glance-grid').getBoundingClientRect();
    return [card.left, card.right, document.querySelector('#quick-chat-launcher').getBoundingClientRect().left]; }"""
# Weather first everywhere: from 901 px a band across the page above the columns (#426), on phones the first card.
COLUMNS = """() => { const box = name => document.querySelector('.briefing-section.' + name).getBoundingClientRect();
    const [w, s, grid] = [box('weather'), box('schedule'), document.querySelector('.glance-grid').getBoundingClientRect()];
    return [Math.round(grid.width - w.width), w.bottom <= s.top]; }"""
# Each tile label: its leading icon is decorative SVG, and the label's own words.
LABELS = """() => [...document.querySelectorAll('.wx-label')].map(label => [
    label.firstElementChild?.matches('svg.data-icon[aria-hidden="true"]'), label.querySelector('bdi')?.textContent || label.textContent.trim(),
    label.querySelector('a.wx-source[aria-label] svg[aria-hidden="true"]') !== null])"""
# Label colour against the background it is painted on, blending translucent layers up to the page.
CONTRAST = """() => {
    const probe = document.createElement('canvas').getContext('2d', {willReadFrequently: true});
    const rgba = color => { probe.clearRect(0, 0, 1, 1); probe.fillStyle = '#000'; probe.fillStyle = color; probe.fillRect(0, 0, 1, 1);
        const [r, g, b, a] = probe.getImageData(0, 0, 1, 1).data; return [r, g, b, a / 255]; };
    const over = (top, under) => top.slice(0, 3).map((c, i) => c * top[3] + under[i] * (1 - top[3]));
    const backdrop = node => { const layers = [];
        for (; node; node = node.parentElement) { const color = rgba(getComputedStyle(node).backgroundColor); if (color[3]) layers.push(color); if (color[3] === 1) break; }
        return layers.reverse().reduce((under, top) => over(top, under), [255, 255, 255]); };
    const light = rgb => { const [r, g, b] = rgb.map(v => { v /= 255; return v <= .03928 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4; });
        return .2126 * r + .7152 * g + .0722 * b; };
    return [...document.querySelectorAll('.wx-label')].map(label => {
        const back = backdrop(label), [a, b] = [light(over(rgba(getComputedStyle(label).color), back)), light(back)];
        return [label.textContent, (Math.max(a, b) + .05) / (Math.min(a, b) + .05)];
    });
}"""


def touching(page, where):
    """Chart labels closer than 2 px side by side on the same line."""
    return [
        f"{where}: chart labels touch {[cell[2] for cell in row]}"
        for row in page.evaluate(ROWS)
        if any(
            right[0] - left[1] < 2 and right[3] < left[4] and left[3] < right[4]
            for left, right in pairwise(row)
        )
    ]


def up_next(browser, url, failures):
    """Up next follows the account's timezone (London), not the device's, and a streamed update keeps one badge."""
    for hour, expected in (
        (8, 1),
        (9, 0),
    ):  # 09:00 and 10:00 in London: the 09:30 check-in is next, then past.
        # A device in New York reads 04:00 or 05:00, when the check-in would still look ahead.
        page = browser.new_page(timezone_id="America/New_York")
        page.clock.set_system_time(datetime(2026, 10, 13, hour, tzinfo=UTC))
        page.goto(url)
        for _ in range(2):
            page.evaluate("document.dispatchEvent(new Event('briefing:updated'))")
        marked = page.evaluate(
            "[document.querySelectorAll('.timeline .ev.next').length, document.querySelectorAll('.badge.next:not([hidden])').length]"
        )
        if marked != [expected, expected]:
            failures.append(
                f"{hour}:00 UTC: Up next marks {marked}, expected {expected}"
            )
        page.close()


def hard_cases(runtime, page, url, failures):
    """The review's narrow cases: a Moderate AQI beside two cards on a 360 px phone, high and low an hour apart on the
    chart, and tomorrow's -12°–-5° with its comparison at 130% text, with and without air quality."""
    path = source_path(runtime, DAY, "gm")
    document = parse(path.read_text())
    frame = document["sections"][0][1][0][2]
    for index, hour in enumerate(frame["hours"]):
        hour[0], hour[2] = 24 if index == 9 else -3 if index == 10 else 10, 70
    path.write_text(encode(document))
    evening = json.loads(json.dumps(frame))
    evening.update(start=frame["start"][:11] + "06:00", past=0)
    for index, hour in enumerate(evening["hours"]):
        hour[0] = -12 + 7 * index / 17
    card = [
        "outlook",
        -12,
        -5,
        "cloud",
        ["dry"],
        "much-cooler",
        "ice",
        [["winter-coat"]],
        evening,
    ]
    path = source_path(runtime, DAY, "gn")
    document = parse(path.read_text())
    document["sections"].insert(0, ["weather", [card], "", "Weather tomorrow"])
    path.write_text(encode(document))
    (runtime / "website-language.json").write_text(json.dumps({"language": "en"}))
    for kind, air in (("gm", 70), ("gn", 40), ("gn", None)):
        if kind == "gn":
            for hour in evening["hours"]:
                hour[2] = air
            document["sections"][0][1][0][8] = evening
            path.write_text(encode(document))
        for width, scale in ((360, 1), (360, 1.3), (390, 1.3)):
            page.set_viewport_size({"width": width, "height": 1000})
            page.goto(url.removesuffix("gm") + kind)
            scale_text(page, scale)
            page.evaluate("document.fonts.ready")
            where = f"{kind} air {air} {width}px {scale:.0%}"
            if spill := page.evaluate(FIT):
                failures.append(f"{where}: stat text spills or tiles collide {spill}")
            failures += touching(page, where)


# Each task circle's centre against the middle of its title's first line.
CIRCLES = """() => [...document.querySelectorAll('.task-card .check')].map(check => {
    const title = check.parentElement, range = document.createRange(), text = [...title.childNodes].find(n => n.nodeType === 3 && n.textContent.trim());
    range.setStart(text, 0); range.setEnd(text, 1);
    const line = range.getClientRects()[0], box = check.getBoundingClientRect();
    return [title.textContent.trim().slice(0, 30), (box.top + box.bottom) / 2 - (line.top + line.bottom) / 2];
})"""


def dry_chart_tasks_and_news(runtime, page, url, failures):
    """A dry day draws no rain bars and a 4° swing still fills half the plot; task circles sit on the title's first
    line; Show all and Hide switch label, chevron, aria-expanded and the stories (#422)."""
    path = source_path(runtime, DAY, "gm")
    original = path.read_text()
    document = parse(original)
    for index, hour in enumerate(document["sections"][0][1][0][2]["hours"]):
        hour[0], hour[1] = 10 + 4 * (index % 9) / 8, 0
    news = next(section for section in document["sections"] if section[0] == "news")
    for block in news[1]:
        block[2] = block[2] * 3
    path.write_text(encode(document))
    (runtime / "website-language.json").write_text(json.dumps({"language": "en"}))
    for width in (1440, 390):
        page.set_viewport_size({"width": width, "height": 1000})
        page.goto(url)
        where = f"dry {width}px"
        if page.locator(".wx-chart.combined .wx-bar").count():
            failures.append(f"{where}: a dry day draws rain bars")
        spread = page.evaluate("""() => { const plot = document.querySelector('.wx-chart.combined .wx-plot');
            const boxes = [...plot.querySelectorAll('.wx-line')].map(line => line.getBBox());
            return (Math.max(...boxes.map(b => b.y + b.height)) - Math.min(...boxes.map(b => b.y))) / plot.viewBox.baseVal.height; }""")
        if spread < 0.5:
            failures.append(f"{where}: a 4° swing spans {spread:.0%} of the plot")
        for title, offset in page.evaluate(CIRCLES):
            if abs(offset) > 2:
                failures.append(
                    f"{where}: circle {offset:+.1f}px off the first line of {title!r}"
                )
        summary = page.locator(".news-all > summary")
        chevron = "getComputedStyle(document.querySelector('.news-all > summary .chevron')).transform"
        preview = page.locator(".news-preview .story:visible").count()
        if (
            summary.get_attribute("aria-expanded") != "false"
            or summary.inner_text() != "Show all 9 stories"
        ):
            failures.append(f"{where}: closed toggle reads {summary.inner_text()!r}")
        closed = page.evaluate(chevron)
        summary.click()
        page.wait_for_selector(
            '.news-all > summary[aria-expanded="true"]', timeout=2000
        )
        shown = page.locator(".news-preview .story:visible").count()
        if (summary.get_attribute("aria-expanded"), summary.inner_text(), shown) != (
            "true",
            f"Hide {9 - preview} stories",
            9,
        ) or page.evaluate(chevron) == closed:
            failures.append(
                f"{where}: open toggle {summary.get_attribute('aria-expanded')} {summary.inner_text()!r} with {shown} stories"
            )
        summary.click()
        if page.locator(".news-preview .story:visible").count() != preview:
            failures.append(f"{where}: Hide left the stories open")
        if summary.get_attribute("aria-expanded") != "false" or not summary.evaluate(
            "node => node === document.activeElement"
        ):
            failures.append(f"{where}: Hide did not keep focus on the toggle")
    path.write_text(original)


def main():
    failures = []
    with tempfile.TemporaryDirectory(
        dir=TEMP_ROOT, prefix="gm-weather-chart-"
    ) as folder:
        runtime = Path(folder)
        server = start_server(fixture(runtime))
        url = f"http://127.0.0.1:{server.server_port}/gm"
        try:
            with sync_playwright() as playwright:
                browser = playwright.chromium.launch()
                page = browser.new_page()
                # Air quality all day "Unhealthy for sensitive groups": the longest AQI word in both languages.
                path = source_path(runtime, DAY, "gm")
                document = parse(path.read_text())
                for hour in document["sections"][0][1][0][2]["hours"]:
                    hour[2] = 120
                path.write_text(encode(document))
                for language in ("en", "zh-CN"):
                    (runtime / "website-language.json").write_text(
                        json.dumps({"language": language})
                    )
                    for width, scale in SIZES:
                        page.set_viewport_size({"width": width, "height": 1000})
                        page.goto(url)
                        scale_text(page, scale)
                        page.evaluate("document.fonts.ready")
                        where = f"{language} {width}px {scale:.0%}"
                        if spill := page.evaluate(FIT):
                            failures.append(
                                f"{where}: stat text spills out of its tile {spill}"
                            )
                        failures += touching(page, where)
                        if width >= 1232:
                            # The column is centred and the secretary button keeps to the right gutter.
                            page.locator("#quick-chat-launcher").wait_for()
                            left, right, launcher = page.evaluate(COLUMN)
                            if abs(left - (width - right)) > 1 or launcher < right:
                                failures.append(
                                    f"{where}: column {left}-{right}, button from {launcher}"
                                )
                        labels = page.evaluate(LABELS)
                        words = (
                            ["Temperature", "Precipitation", "AQI"]
                            if language == "en"
                            else ["气温", "降水", "AQI"]
                        )
                        if [label[1] for label in labels] != words or not all(
                            label[0] and label[2] for label in labels
                        ):
                            failures.append(f"{where}: tile labels {labels}")
                        narrower, above = page.evaluate(COLUMNS)
                        if not above or (width > 900 and narrower > 1):
                            failures.append(
                                f"{where}: weather {narrower}px narrower than the page, above schedule {above}"
                            )
                        (
                            high,
                            status,
                            values,
                            ticks,
                            has_top_values,
                            tick_drift,
                        ) = page.evaluate(RANGE)
                        if (
                            has_top_values
                            or tick_drift > 2
                            or ticks[0] - ticks[1] != ticks[1] - ticks[2]
                            or ticks[0] <= ticks[2]
                            or values.get("hi") != high
                            or values.get("lo") not in status
                        ):
                            failures.append(
                                f"{where}: stated {high} / {status!r}, chart marks {values}, ticks {ticks}, drift {tick_drift:.1f}px, top values {has_top_values}"
                            )
                    if language == "en":
                        page.set_viewport_size({"width": 1440, "height": 1000})
                        page.goto(url)
                        for edition, scheme in SCHEMES:
                            key = "dayScheme" if edition == "gm" else "nightScheme"
                            page.evaluate(
                                "([edition, key, scheme]) => Object.assign(document.documentElement.dataset, {edition, [key]: scheme})",
                                [edition, key, scheme],
                            )
                            ratios = page.evaluate(CONTRAST)
                            assert len(ratios) == 3, ratios
                            for label, ratio in ratios:
                                if ratio < 4.5:
                                    failures.append(
                                        f"{edition} {scheme}: {label} label contrast {ratio:.2f}"
                                    )
                up_next(browser, url, failures)
                dry_chart_tasks_and_news(runtime, page, url, failures)
                hard_cases(runtime, page, url, failures)
                browser.close()
        finally:
            server.shutdown()
    for failure in failures:
        print("FAIL", failure)
    print("PASS" if not failures else f"FAIL {len(failures)} rows")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
