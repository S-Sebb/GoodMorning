"""Rendered scene contrast and static backgrounds with and without reduced motion."""

import json
import re
import sys
import tempfile
from functools import lru_cache
from io import BytesIO
from pathlib import Path
from urllib.parse import urlsplit

from PIL import Image, ImageChops
from playwright.sync_api import expect, sync_playwright

REPO = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(REPO / "src"), str(REPO / "tests"), str(REPO / "tests" / "browser")]
from readme_demo import fixture
from support import TEMP_ROOT, start_server

from goodmorning.security.briefing_gateway import POLICY
from goodmorning.web.briefing_resources import Resources

# Each Morning Sky bird on the briefing page: 'whole' (open sky), 'hidden' (under a card), 'off' the page, or
# 'cut' (part under a card or text, part showing, which reads as a stray mark). The 1600x1000 artwork is scaled
# to max(100vw, 160svh), centred, and right-anchored at 700 px and below.
BIRDS = """birds => {
    const vw = document.documentElement.clientWidth, W = Math.max(vw, 1.6 * innerHeight), s = W / 1600, x0 = vw <= 700 ? vw - W : (vw - W) / 2;
    const y0 = document.body.getBoundingClientRect().top + scrollY;  // The scene is the body's background, wherever the body starts.
    const rects = [];
    for (const node of document.body.querySelectorAll('*')) {
        if (!node.checkVisibility({visibilityProperty: true})) continue;  // Also skips a closed menu's panel.
        const style = getComputedStyle(node);
        if (style.backgroundColor !== 'rgba(0, 0, 0, 0)' || style.backgroundImage !== 'none' || node.matches('img, svg'))
            rects.push(...node.getClientRects());
        for (const text of node.childNodes) if (text.nodeType === 3 && text.textContent.trim()) {
            const range = document.createRange(); range.selectNodeContents(text); rects.push(...range.getClientRects()); }
    }
    const under = (x, y) => rects.some(r => r.width && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom);
    const height = document.documentElement.scrollHeight;
    return birds.map(([bx, by, k]) => {
        let open = 0, covered = 0;
        for (let dx = -20; dx <= 20; dx += 5) for (const dy of [-6, -2, 2]) {
            const x = x0 + (bx + dx * k) * s, y = y0 + (by + dy * k) * s;
            if (x < 0 || x >= vw || y < 0 || y >= height) continue;
            under(x, y - scrollY) ? covered++ : open++;
        }
        return open && covered ? 'cut' : open ? 'whole' : covered ? 'hidden' : 'off';
    });
}"""
# City Lights draws its waterline into the artwork, so it is not a seam.
SCENES = [
    ("gm", "dayScheme", name)
    for name in ("morning-sky", "first-light", "warm", "picnic", "grass-block")
] + [
    ("gn", "nightScheme", name)
    for name in ("starry", "midnight-violet", "picnic", "grass-block")
]
# Hides the content and, by hiding the Sections button, the phone's button strip, leaving only the scene.
HIDE = """hide => { for (const node of document.body.children) node.style.visibility = hide ? 'hidden' : '';
    document.querySelector('#mobile-sections')?.toggleAttribute('hidden', hide); }"""


@lru_cache(maxsize=65536)
def luminance(rgb):
    values = [value / 255 for value in rgb]
    return sum(
        weight
        * (value / 12.92 if value <= 0.04045 else ((value + 0.055) / 1.055) ** 2.4)
        for weight, value in zip((0.2126, 0.7152, 0.0722), values)
    )


def contrast(first, second):
    low, high = sorted((luminance(first), luminance(second)))
    return (high + 0.05) / (low + 0.05)


def sample_frame(page):
    # Deliberately sample real background animation, which DOM animation APIs cannot seek.
    page.evaluate("""() => new Promise(resolve => {
        const start = performance.now();
        function frame(now) {
            if (now - start >= 750) resolve();
            else requestAnimationFrame(frame);
        }
        requestAnimationFrame(frame);
    })""")
    return Image.open(BytesIO(page.screenshot())).convert("RGB")


def check_briefing_page(browser):
    """On the real briefing page Morning Sky's birds sit whole in open sky, and no scene shows a hard seam."""
    flocks = {}
    for phone, name in (
        (False, "morning-sky-briefing.svg"),
        (True, "morning-sky-briefing-phone.svg"),
    ):
        art = (REPO / "assets/web" / name).read_text()
        dx, dy = map(
            float,
            re.search(
                r'class="birds" transform="translate\((-?[\d.]+) (-?[\d.]+)\)', art
            ).groups(),
        )
        flocks[phone] = [
            (float(x) + dx, float(y) + dy, float(k))
            for x, y, k in re.findall(
                r"translate\(([\d.]+) ([\d.]+)\) scale\(([\d.]+)\)", art
            )
        ]
    with tempfile.TemporaryDirectory(dir=TEMP_ROOT, prefix="gm-day-scenes-") as folder:
        server = start_server(fixture(Path(folder)))
        try:
            page = browser.new_page(reduced_motion="reduce")
            for width, height in (
                (1920, 1080),
                (1440, 900),
                (1366, 900),
                (1024, 768),
                (768, 1024),
                (390, 844),
                (360, 740),
            ):
                page.set_viewport_size({"width": width, "height": height})
                page.goto(f"http://127.0.0.1:{server.server_port}/gm")
                page.evaluate(
                    'document.documentElement.dataset.dayScheme = "morning-sky"'
                )
                places = page.evaluate(BIRDS, flocks[width <= 700])
                # A portrait tablet's centred scene leaves the flock off the page; elsewhere some birds show.
                assert "cut" not in places and (
                    "whole" in places or 700 < width < 1024
                ), (width, places)
                if width <= 390:
                    # The saved offline copy has a shorter header; its flock must clear that header too.
                    page.goto(f"http://127.0.0.1:{server.server_port}/offline/gm")
                    page.evaluate(
                        'document.documentElement.dataset.dayScheme = "morning-sky"'
                    )
                    places = page.evaluate(BIRDS, flocks[True])
                    assert "cut" not in places and "whole" in places, (
                        "offline",
                        width,
                        places,
                    )
                    page.goto(f"http://127.0.0.1:{server.server_port}/gm")
                    page.evaluate(
                        'document.documentElement.dataset.dayScheme = "morning-sky"'
                    )
                if width not in (1366, 390):
                    continue
                page.evaluate(HIDE, True)
                for edition, key, name in SCENES:
                    page.evaluate(
                        "([edition, key, name]) => Object.assign(document.documentElement.dataset, {edition, [key]: name})",
                        [edition, key, name],
                    )
                    image = Image.open(
                        BytesIO(page.screenshot(full_page=True))
                    ).convert("L")
                    pixels, columns = image.load(), range(0, image.width, 3)
                    for y in range(1, image.height):
                        jumps = sum(
                            abs(pixels[x, y] - pixels[x, y - 1]) > 10 for x in columns
                        )
                        assert jumps <= 0.9 * len(columns), (
                            width,
                            edition,
                            name,
                            "seam at",
                            y,
                        )
            page.close()
        finally:
            server.shutdown()


def main():
    artifacts = Path(sys.argv[1])
    artifacts.mkdir(parents=True, exist_ok=True, mode=0o700)
    schemes = ("morning-sky", "first-light")
    resources = Resources(REPO / "assets/web")
    errors, results = [], []
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch()
        page = browser.new_page(reduced_motion="reduce")
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.on(
            "console",
            lambda message: (
                errors.append(message.text) if message.type == "error" else None
            ),
        )

        def serve(route):
            path = urlsplit(route.request.url).path
            scheme = path.strip("/")
            resource = resources.paths.get(path)
            assert scheme in schemes or resource is not None, path
            markup = resources.rewrite(
                f'<html data-edition="gm" data-day-scheme="{scheme}">'
                '<head><link rel="stylesheet" href="/briefing.css"><link rel="stylesheet" href="/color-schemes.css"></head><body></body></html>'
            )
            route.fulfill(
                body=resource.data if resource else markup,
                content_type=resource.mime if resource else "text/html",
                headers={"Content-Security-Policy": POLICY},
            )

        page.route("https://day.test/**", serve)
        for scheme in schemes:
            for width in (1920, 1440, 390, 320):
                page.set_viewport_size({"width": width, "height": 1000})
                page.emulate_media(reduced_motion="reduce")
                page.goto("https://day.test/" + scheme)
                expect(page.locator("body")).to_have_css(
                    "background-repeat",
                    "no-repeat, no-repeat, repeat-y"
                    if scheme == "morning-sky"
                    else "no-repeat",
                )
                # Chromium may collapse a repeated list to one value; every layer must still scroll.
                assert set(
                    page.locator("body")
                    .evaluate("node => getComputedStyle(node).backgroundAttachment")
                    .split(", ")
                ) == {"scroll"}
                static = Image.open(
                    BytesIO(
                        page.screenshot(path=str(artifacts / f"{scheme}-{width}.png"))
                    )
                ).convert("RGB")
                colors = static.getcolors(static.width * static.height)
                tokens = page.evaluate("""() => {
                    const style = getComputedStyle(document.documentElement);
                    return Object.fromEntries(['bg', 'ink', 'muted', 'accent', 'surface', 'wash', 'your-bubble'].map(
                        key => [key, style.getPropertyValue('--' + key).trim()]));
                }""")
                rgb = {
                    key: tuple(int(value[index : index + 2], 16) for index in (1, 3, 5))
                    for key, value in tokens.items()
                }
                ratios = {
                    key: min(contrast(rgb[key], pixel) for _, pixel in colors)
                    for key in ("ink", "muted", "accent")
                }
                for key, ratio in ratios.items():
                    assert ratio >= 4.5, (scheme, width, key, ratio)
                    for paper in ("surface", "wash", "your-bubble"):
                        assert contrast(rgb[key], rgb[paper]) >= 4.5, (
                            scheme,
                            key,
                            paper,
                        )
                assert (
                    ImageChops.difference(static, sample_frame(page)).getbbox() is None
                )
                layout = page.locator("body").bounding_box()
                page.emulate_media(reduced_motion="no-preference")
                frames = [sample_frame(page) for _ in range(3)]
                moving = any(
                    ImageChops.difference(frames[0], frame).getbbox()
                    for frame in frames[1:]
                )
                # Animated background images repaint the whole page body on every frame.
                assert not moving, (scheme, width)
                assert page.locator("body").bounding_box() == layout
                page.emulate_media(reduced_motion="reduce")
                assert (
                    ImageChops.difference(static, sample_frame(page)).getbbox() is None
                )
                page.evaluate('document.body.style.minHeight = "12000px"')
                scale = max(width, 1600) / 1600
                for depth in (2000, 4200, 8000, 11000):
                    page.evaluate("y => window.scrollTo(0, y)", depth)
                    lower = Image.open(
                        BytesIO(
                            page.screenshot(
                                path=str(
                                    artifacts / f"{scheme}-{width}-depth-{depth}.png"
                                )
                            )
                        )
                    ).convert("RGB")
                    lower_colors = lower.getcolors(lower.width * lower.height)
                    # Morning Sky's clouds continue; First Light settles into plain paper instead of repeating.
                    if scheme == "morning-sky":
                        assert len(lower_colors) > 20, (
                            scheme,
                            width,
                            depth,
                            "Solid fallback background",
                        )
                    elif depth >= 1800 * scale:
                        assert [pixel for _, pixel in lower_colors] == [rgb["bg"]], (
                            scheme,
                            width,
                            depth,
                        )
                    for key in ("ink", "muted", "accent"):
                        ratio = min(
                            contrast(rgb[key], pixel) for _, pixel in lower_colors
                        )
                        assert ratio >= 4.5, (scheme, width, depth, key, ratio)
                    assert (
                        ImageChops.difference(lower, sample_frame(page)).getbbox()
                        is None
                    )
                units = (
                    (1000, 2000, 3000, 5000, 9000)
                    if scheme == "morning-sky"
                    else (1800,)
                )
                seams = [round(seam * scale) for seam in units]
                for seam in seams:
                    page.evaluate("y => window.scrollTo(0, y - 50)", seam)
                    image = Image.open(BytesIO(page.screenshot())).convert("RGB")
                    delta = ImageChops.difference(
                        image.crop((0, 49, width, 50)), image.crop((0, 50, width, 51))
                    )
                    assert max(high for low, high in delta.getextrema()) <= 32, (
                        scheme,
                        width,
                        seam,
                        "Visible seam",
                    )
                page.evaluate(
                    'document.body.style.minHeight = ""; window.scrollTo(0, 0)'
                )
                assert not page.evaluate(
                    "document.documentElement.scrollWidth > innerWidth"
                )
                results.append(
                    {
                        "scheme": scheme,
                        "width": width,
                        "minimumSceneContrast": {
                            key: round(ratio, 2) for key, ratio in ratios.items()
                        },
                        "motion": moving,
                        "reducedMotionStatic": True,
                        "continuedAt": [2000, 4200, 8000, 11000],
                        "seamsChecked": list(seams),
                    }
                )
        assert not errors, errors
        check_briefing_page(browser)
        browser.close()
    report = {"scenes": results, "pageErrors": 0}
    (artifacts / "result.json").write_text(json.dumps(report, indent=2))
    print(json.dumps(report))


if __name__ == "__main__":
    main()
