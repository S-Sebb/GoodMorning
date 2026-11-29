"""The Glance weather card: the three stats fit, their labels stay readable, the chart's labels stay apart
and the stated range is the chart's own high and low, in both languages and every colour scheme.

python tests/browser/weather_chart.py
Uses the README demo's fictional morning; no network or model calls.
"""

import json
import sys
import tempfile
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
# Anything spilling out of a stat tile, and each chart label row's text extents.
FIT = """() => [...document.querySelectorAll('.wx-stat')].flatMap(tile => [...tile.children].filter(
    part => part.scrollWidth > part.clientWidth + 1 || part.getBoundingClientRect().right > tile.getBoundingClientRect().right + 1
).map(part => part.textContent))"""
ROWS = """() => [...document.querySelectorAll('.wx-chart .wx-row')].map(row => [...row.children].filter(cell => cell.textContent).map(cell => {
    const range = document.createRange(); range.selectNodeContents(cell);
    const box = range.getBoundingClientRect(); return [box.left, box.right, cell.textContent];
}))"""
RANGE = """() => [document.querySelector('.wx-stat.temp .wx-big').textContent, document.querySelector('.wx-stat.temp .wx-status').textContent,
    Object.fromEntries([...document.querySelectorAll('.wx-mark')].map(mark => [mark.classList[1],
        document.querySelector('.wx-values').children[Math.round(parseFloat(mark.getAttribute('d').slice(1)) / 10 - .5)].textContent]))]"""
COLUMN = """() => { const card = document.querySelector('.briefing-section').getBoundingClientRect();
    return [card.left, card.right, document.querySelector('#quick-chat-launcher').getBoundingClientRect().left]; }"""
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
                        for row in page.evaluate(ROWS):
                            if any(
                                right[0] - left[1] < 2 for left, right in pairwise(row)
                            ):
                                failures.append(
                                    f"{where}: chart labels touch {[cell[2] for cell in row]}"
                                )
                        if width >= 1232:
                            # The column is centred and the secretary button keeps to the right gutter.
                            page.locator("#quick-chat-launcher").wait_for()
                            left, right, launcher = page.evaluate(COLUMN)
                            if abs(left - (width - right)) > 1 or launcher < right:
                                failures.append(
                                    f"{where}: column {left}-{right}, button from {launcher}"
                                )
                        high, status, values = page.evaluate(RANGE)
                        if values.get("hi") != high or values.get("lo") not in status:
                            failures.append(
                                f"{where}: stated {high} / {status!r}, chart marks {values}"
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
                browser.close()
        finally:
            server.shutdown()
    for failure in failures:
        print("FAIL", failure)
    print("PASS" if not failures else f"FAIL {len(failures)} rows")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
