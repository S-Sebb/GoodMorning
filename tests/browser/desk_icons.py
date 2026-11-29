"""Check decorative icons, translations and narrow layouts with synthetic records."""

import argparse
import base64
import sys
import tempfile
from datetime import UTC, datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from support import TEMP_ROOT, returning_viewer, start_server
from test_weekly_schedule import make_runtime

from goodmorning.briefings.briefing_document import encode
from goodmorning.runtime_files import set_profile_fields


def check(app, url, shots):
    from playwright.sync_api import expect, sync_playwright

    with sync_playwright() as playwright:
        browser = playwright.chromium.launch()
        page = browser.new_page()
        errors, failures = [], []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.on(
            "response",
            lambda response: (
                failures.append(response.url)
                if response.status >= 400 and "/assets/" in response.url
                else None
            ),
        )
        cases = 0
        for language in ("en", "zh-CN"):
            page.goto(url + "/schedule")
            page.locator("#prefs-menu summary").click()
            page.locator("#website-language").select_option(language)
            expect(page.locator("html")).to_have_attribute("lang", language)
            for theme, hour in (("gm", 12), ("gn", 21)):
                app.now = lambda hour=hour: datetime(2026, 10, 13, hour, tzinfo=UTC)
                bar = {}  # Phone page-bar item sizes by route and width.
                tiles = {}  # Date-tile heights by route and width.
                for route in (
                    "/gm",
                    "/gn",
                    "/schedule",
                    "/letters",
                    "/chat",
                    "/about-me",
                ):
                    for width in (1500, 1440, 1280, 1024, 820, 390, 320):
                        page.set_viewport_size({"width": width, "height": 900})
                        page.goto(url + route)
                        page.evaluate("document.fonts.ready")
                        links = page.locator(".edition-switch .edition-link")
                        expect(links).to_have_count(6)
                        labels = (
                            [
                                "Morning",
                                "Evening",
                                "Schedule",
                                "Letters",
                                "Secretary",
                                "About me",
                            ]
                            if language == "en"
                            else ["早报", "晚报", "日程", "来信", "秘书", "关于我"]
                        )
                        for link, label in zip(links.all(), labels):
                            expect(link).to_have_accessible_name(label)
                            icon = link.evaluate(
                                'el => { const s = getComputedStyle(el, "::before"); return {image: s.backgroundImage, width: parseFloat(s.width), height: parseFloat(s.height)}; }'
                            )
                            size = (
                                18 if route == "/chat" and width <= 700 else 20
                            )  # Compact phone chat header.
                            assert (
                                icon["image"].startswith('url("data:image/')
                                and icon["width"] >= size
                                and icon["height"] >= size
                            ), icon
                        boxes = links.evaluate_all(
                            "nodes => nodes.map(node => {const r=node.getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom};})"
                        )
                        assert all(
                            0 <= box["left"] < box["right"] <= width for box in boxes
                        ), boxes
                        assert all(
                            a["right"] <= b["left"] + 1
                            for a, b in zip(boxes, boxes[1:])  # noqa: RUF007
                        ), boxes
                        assert not page.evaluate(
                            "document.documentElement.scrollWidth > innerWidth"
                        ), (route, width, language)
                        if width in (1500, 1280, 1024):
                            # Top controls and page bar end on the top bar's edge on every page: the frame less its gutter.
                            # Read the gutter from the masthead: Schedule's week grid takes a narrower one of its own.
                            # Date tiles end there too, except from 1232 px, where a briefing centres its 1120 px column
                            # (plus 24 px gutters) below a top bar that stays put.
                            edges = page.evaluate("""() => {
                                const right = nodes => Math.max(...[...nodes].map(node => node.getBoundingClientRect().right));
                                const masthead = document.querySelector('.masthead'), page = document.documentElement.clientWidth;
                                const gutter = parseFloat(getComputedStyle(masthead).getPropertyValue('--content-gutter'));
                                const picker = document.querySelector('.week-picker');
                                const column = parseFloat(getComputedStyle(document.body).getPropertyValue('--column'));
                                const frame = (page + Math.min(page, 1440)) / 2 - gutter;
                                return {frame, column: document.body.classList.contains('briefing-letter') && page >= 1232 ? (page + column + 48) / 2 - 24 : frame,
                                    toolbar: right(document.querySelectorAll('.toolbar-row > :not(#update-slot), #update-slot > *')),
                                    bar: right(document.querySelectorAll('.edition-switch .edition-link')), tiles: picker && picker.getBoundingClientRect().right};
                            }""")
                            assert edges["tiles"] is not None or route not in (
                                "/gm",
                                "/gn",
                            ), edges
                            assert (
                                abs(edges["toolbar"] - edges["frame"]) <= 1
                                and abs(edges["bar"] - edges["frame"]) <= 1
                                and (
                                    edges["tiles"] is None
                                    or abs(edges["tiles"] - edges["column"]) <= 1
                                )
                            ), (route, width, language, edges)
                        if route in ("/gm", "/gn"):
                            # Morning has "Not generated" days and Evening none; both rows keep one tile height, in both styles.
                            saved = page.evaluate(
                                "document.documentElement.dataset.style"
                            )
                            for style in (saved, "pixel"):
                                tiles[route, width, style] = page.evaluate(
                                    """async style => {
                                        document.documentElement.dataset.style = style;
                                        await document.fonts.ready;  // The pixel faces load on first use.
                                        return [...new Set([...document.querySelectorAll('.week-picker a')].map(node => Math.round(node.getBoundingClientRect().height)))];
                                    }""",
                                    style,
                                )
                                assert len(tiles[route, width, style]) == 1, (
                                    route,
                                    width,
                                    language,
                                    style,
                                    tiles[route, width, style],
                                )
                                if route == "/gn":
                                    assert (
                                        tiles[route, width, style]
                                        == tiles["/gm", width, style]
                                    ), (
                                        width,
                                        language,
                                        style,
                                        tiles["/gm", width, style],
                                        tiles[route, width, style],
                                    )
                            page.evaluate(
                                "style => { document.documentElement.dataset.style = style; }",
                                saved,
                            )
                        if width <= 390:
                            # The highlight is the ::after pill; each corner of the label's ink box must sit inside its rounded shape.
                            label = page.locator(".edition-link.selected").evaluate("""el => {
                                const r = el.getBoundingClientRect(), s = getComputedStyle(el), pill = getComputedStyle(el, '::after'), range = document.createRange();
                                range.selectNodeContents(document.createTreeWalker(el, NodeFilter.SHOW_TEXT).nextNode());
                                const lines = [...range.getClientRects()], context = document.createElement('canvas').getContext('2d');
                                context.font = `${s.fontWeight} ${s.fontSize} ${s.fontFamily}`;
                                const m = context.measureText(el.textContent.trim()), first = lines[0], baseline = first.top + (first.height - m.fontBoundingBoxAscent - m.fontBoundingBoxDescent) / 2 + m.fontBoundingBoxAscent;
                                const ink = lines.length === 1 ? {left: first.left, right: first.right, top: baseline - m.actualBoundingBoxAscent, bottom: baseline + m.actualBoundingBoxDescent}
                                    : {left: Math.min(...lines.map(line => line.left)), right: Math.max(...lines.map(line => line.right)), top: first.top, bottom: lines.at(-1).bottom};
                                const left = r.left + parseFloat(pill.left), right = r.right - parseFloat(pill.right), top = r.top + parseFloat(pill.top), bottom = r.bottom - parseFloat(pill.bottom);
                                const radius = Math.min(parseFloat(pill.borderTopLeftRadius), (right - left) / 2, (bottom - top) / 2);
                                const inside = (x, y) => Math.hypot(x - Math.min(Math.max(x, left + radius), right - radius), y - Math.min(Math.max(y, top + radius), bottom - radius)) <= radius;
                                return [[ink.left, ink.top], [ink.right, ink.top], [ink.left, ink.bottom], [ink.right, ink.bottom]].every(([x, y]) => inside(x, y));
                            }""")
                            assert label, (route, width, language)
                            bar[route, width] = [
                                (
                                    round(box["right"] - box["left"]),
                                    round(box["bottom"] - box["top"]),
                                )
                                for box in boxes
                            ]
                            if route in ("/letters", "/about-me"):
                                assert bar[route, width] == bar["/gm", width], (
                                    route,
                                    width,
                                    language,
                                    bar[route, width],
                                    bar["/gm", width],
                                )
                        # Header: the wordmark stands alone; Settings, Account and What's new each show an icon and their name,
                        # on one line down to 320px; desktop menus keep their ▾.
                        expect(page.locator(".wordmark > *")).to_have_count(0)
                        settings = page.locator("#prefs-menu > summary")
                        expect(settings).to_have_accessible_name(
                            "Settings" if language == "en" else "设置"
                        )
                        notes = page.locator("#site-update-toggle")
                        expect(notes).to_have_attribute("data-state", "current")
                        expect(notes).to_have_accessible_name(
                            "What’s new: view patch notes"
                            if language == "en"
                            else "最近更新：查看更新日志"
                        )
                        expect(notes.locator("span")).to_have_text(
                            "What’s new" if language == "en" else "最近更新"
                        )
                        buttons = page.locator(
                            ".toolbar-row .menu > summary, #site-update-toggle"
                        )
                        tops = set()
                        for button in buttons.all():
                            expect(button.locator("svg")).to_be_visible()
                            expect(
                                button.locator(".menu-label, :scope > span")
                            ).to_be_visible()
                            box = button.bounding_box()
                            assert box["height"] >= 36, (route, width, box)
                            tops.add(round(box["y"]))
                        assert len(tops) == 1, (route, width, language, tops)
                        for menu in page.locator(".toolbar-row .menu > summary").all():
                            # The arrow is decorative: empty alt text keeps it out of the accessible name.
                            arrow = menu.evaluate(
                                'el => getComputedStyle(el, "::after").content'
                            )
                            assert (
                                arrow.startswith('"▾"')
                                if width > 700
                                else arrow == "none"
                            ), (menu, width, arrow)
                        if route == "/chat":
                            expect(page.locator("[data-starter]")).to_have_count(3)
                        if route == "/letters":
                            # No letters yet: the envelope and one sentence; the tab names the page.
                            empty = page.locator(".letters-empty")
                            assert "data:image/" in empty.evaluate(
                                'el => getComputedStyle(el, "::before").backgroundImage'
                            )
                            expect(empty.locator("p")).to_have_count(1)
                            expect(empty.locator("h1")).to_have_class("visually-hidden")
                        if (
                            shots
                            and route in ("/schedule", "/chat")
                            and width in (1440, 390)
                        ):
                            page.mouse.move(0, 0)
                            page.evaluate(
                                "new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))"
                            )
                            page.locator("html").evaluate(
                                "element => Promise.all(element.getAnimations({subtree: true}).map(animation => animation.finished.catch(() => {})))"
                            )
                            page.screenshot(
                                path=str(
                                    shots
                                    / f"{route[1:]}-{theme}-{language}-{width}.png"
                                )
                            )
                        cases += 1
        # The About me icon follows the saved gender and is neutral until one is saved.
        page.set_viewport_size({"width": 390, "height": 900})
        for gender, person in (
            ("", "neutral"),
            ("woman", "woman"),
            ("man", "man"),
            ("unspecified", "neutral"),
        ):
            set_profile_fields(app.runtime, {"gender": gender})
            page.goto(url + "/schedule")
            link = page.locator('.edition-switch .edition-link[href="/about-me"]')
            expect(link).to_have_attribute("data-person", person)
            image = link.evaluate(
                'el => getComputedStyle(el, "::before").backgroundImage'
            )
            icon = base64.b64encode(
                (
                    Path(__file__).resolve().parents[2]
                    / f"assets/web/icons/desk-person-{person}.png"
                ).read_bytes()
            ).decode()
            assert icon in image, (person, image[:60])
            if shots:
                page.locator(".masthead").screenshot(
                    path=str(shots / f"bar-{gender or 'unset'}-390.png")
                )
        slides = check_slides(browser, url)
        assert not errors, errors
        assert not failures, failures
        browser.close()
        print(
            f"{cases} page/language/theme/viewport combinations passed; no asset failures or browser errors."
        )
        print(f"Page-bar highlight slid between all {slides} ordered page pairs.")


SLIDE_PROBE = """{
    // Record each page-bar slide's keyframes and the links' boxes at its start, relative to the bar.
    window.slides = [];
    const animate = Element.prototype.animate;
    Element.prototype.animate = function (frames, options) {
        if (this.classList.contains('page-bar-pill')) {
            const bar = this.parentElement.getBoundingClientRect();
            const links = [...this.parentElement.querySelectorAll('a.edition-link')].map(link => {
                const box = link.getBoundingClientRect();
                return [box.left - bar.left, box.top - bar.top, box.width, box.height].map(Math.round);
            });
            window.slides.push({frames: frames.map(frame => ['left', 'top', 'width', 'height'].map(side => Math.round(parseFloat(frame[side])))), links});
        }
        return animate.call(this, frames, options);
    };
}"""


def check_slides(browser, url):
    """Clicking a page slides the highlight from the page just left; direct visits, reloads and reduced motion do not."""
    from playwright.sync_api import expect

    routes = ("/gm", "/gn", "/schedule", "/letters", "/chat", "/about-me")
    pairs = 0
    for width in (1280, 390):
        context = browser.new_context(viewport={"width": width, "height": 900})
        context.add_init_script(SLIDE_PROBE)
        page = context.new_page()
        for start in routes:
            for index, route in enumerate(routes):
                if route == start:
                    continue
                page.goto(url + start)
                page.locator(f".edition-switch a.edition-link >> nth={index}").click()
                page.wait_for_url(f"**{route}")
                expect(page.locator(".page-bar-pill")).to_have_count(0)
                selected = page.locator(".edition-switch .edition-link.selected")
                expect(selected).to_have_count(1)
                expect(selected).to_have_attribute("href", route)
                slides = page.evaluate("window.slides")
                assert len(slides) == 1, (start, route, slides)
                frames, links = slides[0]["frames"], slides[0]["links"]
                assert frames == [links[routes.index(start)], links[index]], (
                    width,
                    start,
                    route,
                    slides,
                )
                pairs += 1
        # A direct visit, then a reload, never slides.
        for visit in ("goto", "reload"):
            page.goto(url + "/letters") if visit == "goto" else page.reload()
            page.wait_for_load_state()
            assert page.evaluate("window.slides") == [], (
                "a direct visit or reload slid the highlight"
            )
        context.close()
    context = browser.new_context(
        viewport={"width": 1280, "height": 900}, reduced_motion="reduce"
    )
    context.add_init_script(SLIDE_PROBE)
    page = context.new_page()
    page.goto(url + "/gm")
    page.locator('.edition-switch a.edition-link[href="/letters"]').click()
    page.wait_for_url("**/letters")
    page.wait_for_load_state()
    assert page.evaluate("window.slides") == [], (
        "the highlight slid under reduced motion"
    )
    expect(page.locator(".edition-switch .edition-link.selected")).to_have_attribute(
        "href", "/letters"
    )
    context.close()
    return pairs // 2


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    if args.screenshots:
        args.screenshots.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as temporary:
        app = make_runtime(Path(temporary))
        # A saved briefing brings the date tiles and the quick-chat corner beside the reading column.
        document = encode(
            {
                "v": 1,
                "lang": "en",
                "greeting": "Synthetic layout test.",
                "opening": "Synthetic records.",
                "sections": [
                    [
                        "notes",
                        [["p", "Synthetic reading content."]],
                        "",
                        "Synthetic section",
                    ]
                ],
            }
        )
        # Evening has the whole week saved; Morning only today, so its other days say "Not generated".
        (Path(temporary) / "daily" / "2026-10-13.gm.json").write_text(document)
        for day in range(7, 14):
            (Path(temporary) / "daily" / f"2026-10-{day:02}.gn.json").write_text(
                document
            )
        returning_viewer(app.runtime)
        server = start_server(app)
        try:
            check(app, f"http://127.0.0.1:{server.server_address[1]}", args.screenshots)
        finally:
            server.shutdown()
            server.server_close()


if __name__ == "__main__":
    main()
