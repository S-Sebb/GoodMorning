"""Rendered scene contrast and static backgrounds with and without reduced motion."""

import json
import sys
from functools import lru_cache
from io import BytesIO
from pathlib import Path
from urllib.parse import urlsplit

from PIL import Image, ImageChops
from playwright.sync_api import expect, sync_playwright

REPO = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(REPO / "src"), str(REPO / "tests")]

from goodmorning.security.briefing_gateway import POLICY
from goodmorning.web.briefing_resources import Resources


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
                '<head><link rel="stylesheet" href="/color-schemes.css"></head><body></body></html>'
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
                    "background-repeat", "no-repeat"
                )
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
                assert not moving, (scheme, width)
                assert page.locator("body").bounding_box() == layout
                page.emulate_media(reduced_motion="reduce")
                assert (
                    ImageChops.difference(static, sample_frame(page)).getbbox() is None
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
                    }
                )
        assert not errors, errors
        browser.close()
    report = {"scenes": results, "pageErrors": 0}
    (artifacts / "result.json").write_text(json.dumps(report, indent=2))
    print(json.dumps(report))


if __name__ == "__main__":
    main()
