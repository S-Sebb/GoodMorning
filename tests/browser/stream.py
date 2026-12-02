"""Section publication browser experiment with an isolated agent, never a paid model."""

import json
import subprocess
import sys
import tempfile
from datetime import date as Date
from datetime import timedelta
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "src"))
sys.path.insert(0, str(REPO / "tests"))
from support import TEMP_ROOT, FakeChamber

from goodmorning.web.briefing_server import BrowserApp, serve_live


def fixture(root):
    from support import returning_viewer

    returning_viewer(root)

    class StreamChamber(FakeChamber):
        def pending(self, session):
            if (root / "outage").exists():
                raise TimeoutError("Mock secretary outage")
            forms, permissions = super().pending(session)
            if (root / "ask").exists():
                forms = [
                    {
                        "id": "frm_later",
                        "title": "One detail before the next section",
                        "fields": [
                            {
                                "key": "detail",
                                "title": "Your preference",
                                "type": "string",
                                "required": True,
                            }
                        ],
                    }
                ]
            return forms, permissions

        def request(self, path, body=None, method=None):
            if path.endswith("/frm_later") and method == "DELETE":
                (root / "ask").unlink(missing_ok=True)
            return super().request(path, body, method)

        def control(self, action, **kwargs):
            if action == "session.send":
                self.busy = True  # The continued run streams the remaining sections.
            # While the stop file exists, the agent has stopped and its session is idle.
            if action == "session.status" and (root / "stop").exists():
                return {"sessionStatus": {"type": "idle"}}
            return super().control(action, **kwargs)

    serve_live(BrowserApp(root, StreamChamber()), 0)


def run(artifacts):
    from playwright.sync_api import expect, sync_playwright

    if artifacts:
        artifacts.mkdir(parents=True, exist_ok=True, mode=0o700)
    results = []
    anchored_cases = 0
    with sync_playwright() as p:
        browser = p.chromium.launch()
        for kind in ("gm", "gn"):
            for width, height in ((1440, 900), (390, 844), (320, 568)):
                with tempfile.TemporaryDirectory(
                    dir=TEMP_ROOT, prefix="gm-stream-"
                ) as directory:
                    root = Path(directory)
                    (root / "profile.md").write_text(
                        "secretary_language: English\ntimezone: Europe/London\ncity: London, GB\nnews_country: GB\n"
                    )
                    (root / "daily").mkdir()
                    server = subprocess.Popen(
                        [sys.executable, __file__, "--serve", directory],
                        stdout=subprocess.PIPE,
                        stderr=subprocess.PIPE,
                        text=True,
                    )
                    address = (
                        server.stdout.readline()
                        .strip()
                        .removeprefix("Private live viewer: ")
                    )
                    page = browser.new_page(
                        viewport={"width": width, "height": height},
                        reduced_motion="no-preference",
                        has_touch=width < 700,
                    )
                    errors, previews = [], []
                    page.on("pageerror", lambda error: errors.append(str(error)))  # noqa: B023

                    def response(response):
                        if "/preview?" in response.url:
                            previews.append(  # noqa: B023
                                {
                                    **response.json(),
                                    "_after": int(response.url.rsplit("after=", 1)[1]),
                                }
                            )

                    page.on("response", response)

                    def screenshot(label):
                        if artifacts:
                            page.evaluate(  # noqa: B023
                                'if (document.activeElement.matches(".skip-link")) document.activeElement.blur()'
                            )
                            page.screenshot(  # noqa: B023
                                path=str(artifacts / f"{kind}-{width}-{label}.png"),  # noqa: B023
                                full_page=True,
                            )

                    def command(script, *args):
                        result = subprocess.run(  # noqa: PLW1510
                            [
                                sys.executable,
                                str(REPO / "scripts/goodmorning.py"),
                                script,
                                "--secretary-dir",
                                directory,
                                *args,
                            ],
                            capture_output=True,
                            text=True,
                        )
                        assert result.returncode == 0, result.stdout + result.stderr
                        return json.loads(result.stdout)

                    try:
                        page.goto(address + f"/{kind}")
                        expect(page.locator("#generate")).to_be_visible()
                        expect(page.locator(".briefing-section")).to_have_count(0)
                        expect(page.locator("#mobile-sections")).to_be_hidden()
                        page.locator("#generate").click()
                        expect(
                            page.get_by_role("heading", name="How did today go?")
                        ).to_be_visible()
                        page.get_by_text("No completion report", exact=True).click()
                        page.get_by_role("button", name="Send answer").click()
                        page.get_by_role("button", name="Allow once").click()
                        expect(page.locator("#agent-questions")).to_be_empty()
                        config = json.loads(
                            page.locator("#browser-config").get_attribute("data-config")
                        )
                        date = config["date"]
                        schedule_date = (
                            (Date.fromisoformat(date) + timedelta(days=1)).isoformat()
                            if kind == "gn"
                            else date
                        )
                        jobs = json.loads((root / "browser-jobs/jobs.json").read_text())
                        job = jobs[date + "." + kind]["id"]
                        tags = (
                            ["weather", "news", "schedule", "nice-to-do", "reminders"]
                            if kind == "gm"
                            else ["today", "still-open", "tomorrow", "notes"]
                        )
                        titles = (
                            [
                                "Weather",
                                "Yesterday’s news",
                                "Schedule",
                                "Nice-to-do",
                                "Reminders",
                            ]
                            if kind == "gm"
                            else ["Today", "Still open", "Tomorrow", "Notes"]
                        )
                        plan = list(map(list, zip(tags, titles)))
                        draft, plan_file = root / "draft.json", root / "plan.json"
                        document = {
                            "v": 1,
                            "greeting": "Morning, let’s begin."
                            if kind == "gm"
                            else "Evening, take a breath.",
                            "opening": "We’ll take this one section at a time.",
                            "sections": [],
                        }
                        draft.write_text(json.dumps(document))
                        plan_file.write_text(json.dumps(plan))
                        command(
                            "stream",
                            "--job",
                            job,
                            "--answer-file",
                            str(draft),
                            "--plan-file",
                            str(plan_file),
                        )
                        expect(page.locator("h1")).to_have_text(document["greeting"])
                        # Sections stay hidden until the first ready section arrives (#445).
                        expect(page.locator(".briefing-section")).to_have_count(0)
                        expect(page.locator("#mobile-sections")).to_be_hidden()
                        expect(page.locator(".plan-chips li")).to_have_count(len(plan))
                        expect(page.locator(".plan-chips li.is-working")).to_have_count(
                            1
                        )
                        hero_top_before = page.locator(".hero-stage").bounding_box()[
                            "y"
                        ]
                        screenshot("before-first-section")
                        first_block = (
                            [
                                "weather",
                                [
                                    [
                                        "temperature",
                                        "14°C",
                                        "Synthetic forecast; take a jacket.",
                                    ],
                                    [
                                        "precipitation",
                                        "40%",
                                        "Rain possible after 15:00.",
                                    ],
                                    ["air", "31", "Good air."],
                                ],
                            ]
                            if kind == "gm"
                            else [
                                "tasks",
                                [
                                    [
                                        "partial",
                                        "Read the paper",
                                        "Two methods sections reviewed; the conclusion remains open.",
                                    ]
                                ],
                            ]
                        )
                        notes = [
                            "Allow room for the rain."
                            if kind == "gm"
                            else "The methods review is useful progress."
                        ]
                        for index, (tag, title) in enumerate(plan):
                            if tag in ("nice-to-do", "still-open"):
                                command("stream", "--job", job, "--skip-next")
                                expect(
                                    page.locator(f"#section-{index + 1}")
                                ).to_be_hidden()
                                continue
                            block = (
                                first_block
                                if index == 0
                                else (
                                    [
                                        "news",
                                        "World",
                                        [
                                            [
                                                "Synthetic headline",
                                                "A full cited summary for the experiment.",
                                                [
                                                    [
                                                        "Publisher",
                                                        "https://example.org/story",
                                                    ]
                                                ],
                                            ]
                                        ],
                                    ]
                                    if tag == "news"
                                    else [
                                        "agenda",
                                        [
                                            [
                                                schedule_date,
                                                "10:00",
                                                "Synthetic planning meeting",
                                                "Office",
                                                "Bring the notes.",
                                            ]
                                        ],
                                    ]
                                    if tag in ("schedule", "tomorrow")
                                    else [
                                        "p",
                                        "Clarify the pending idea before changing the plan.",
                                    ]
                                )
                            )
                            note = (
                                notes[0]
                                if index == 0
                                else "Keep a little space around the next step."
                            )
                            blocks = [block]
                            if tag in ("schedule", "tomorrow"):
                                blocks.append(
                                    [
                                        "flexible",
                                        [
                                            [
                                                schedule_date,
                                                "open",
                                                "Synthetic untimed work",
                                                "Keep it in the schedule, not notes.",
                                            ]
                                        ],
                                    ]
                                )
                            document["sections"].append([tag, blocks, note, title])
                            draft.write_text(json.dumps(document))
                            command("stream", "--job", job, "--answer-file", str(draft))
                            expect(
                                page.locator(f"#section-{index + 1}")
                            ).not_to_have_attribute("data-pending", "true")
                            assert not (root / "daily" / f"{date}.{kind}.json").exists()
                            assert not page.evaluate(
                                "document.documentElement.scrollWidth > innerWidth"
                            )
                            if tag in ("schedule", "tomorrow"):
                                expect(
                                    page.locator(
                                        f"#section-{index + 1} .flexible-schedule"
                                    )
                                ).to_contain_text("Synthetic untimed work")
                            if index == 0:
                                hero_top_after = page.locator(
                                    ".hero-stage"
                                ).bounding_box()["y"]
                                assert abs(hero_top_after - hero_top_before) < 1, (
                                    hero_top_before,
                                    hero_top_after,
                                )
                                expect(
                                    page.locator(".briefing-section[data-pending]")
                                ).to_have_count(len(plan) - 1)
                                expect(
                                    page.locator(".briefing-section.is-working")
                                ).to_have_count(1)
                                expect(
                                    page.locator(".plan-chips li.is-done")
                                ).to_have_count(1)
                                expect(
                                    page.locator(".plan-chips li.is-working")
                                ).to_have_count(1)
                                if width < 700:
                                    expect(
                                        page.locator("#mobile-sections")
                                    ).to_be_visible()
                                page.emulate_media(reduced_motion="reduce")
                                assert (
                                    page.locator(
                                        ".is-working .loader-scene .a1"
                                    ).first.evaluate(
                                        "el => getComputedStyle(el).animationName"
                                    )
                                    == "none"
                                )
                                assert (
                                    page.locator(
                                        ".is-working .skeleton-lines"
                                    ).evaluate(
                                        "el => getComputedStyle(el).animationName"
                                    )
                                    == "none"
                                )
                                page.emulate_media(reduced_motion="no-preference")
                                page.locator("#section-1").scroll_into_view_if_needed()
                                page.evaluate(
                                    'window.firstPublished = document.querySelector("#section-1")'
                                )
                                screenshot("first-section-readable")
                                (root / "ask").write_text("ask")
                                expect(
                                    page.get_by_role(
                                        "heading",
                                        name="One detail before the next section",
                                    )
                                ).to_be_visible()
                                expect(
                                    page.locator(".briefing-section.is-working")
                                ).to_have_count(0)
                                page.get_by_role(
                                    "textbox", name="Your preference"
                                ).fill("Keep the already published section unchanged.")
                                page.evaluate("poll()")
                                expect(
                                    page.get_by_role("textbox", name="Your preference")
                                ).to_have_value(
                                    "Keep the already published section unchanged."
                                )
                                screenshot("paused-with-first-section")
                                page.reload()
                                expect(
                                    page.locator("#section-1")
                                ).not_to_have_attribute("data-pending", "true")
                                expect(
                                    page.get_by_role(
                                        "heading",
                                        name="One detail before the next section",
                                    )
                                ).to_be_visible()
                                page.get_by_role(
                                    "textbox", name="Your preference"
                                ).fill("Continue.")
                                page.get_by_role("button", name="Send answer").click()
                                expect(page.locator("#agent-questions")).to_be_empty()
                                # A secretary outage must not hide a durable preview on refresh.
                                (root / "outage").write_text("outage")
                                page.reload()
                                expect(
                                    page.locator("#generation-status")
                                ).to_contain_text("connection is unavailable")
                                expect(
                                    page.locator("#section-1")
                                ).not_to_have_attribute("data-pending", "true")
                                expect(
                                    page.locator(".briefing-section.is-working")
                                ).to_have_count(0)
                                (root / "outage").unlink()
                                page.reload()
                                expect(
                                    page.locator("#section-1")
                                ).not_to_have_attribute("data-pending", "true")
                                page.evaluate(
                                    'window.firstPublished = document.querySelector("#section-1")'
                                )
                            else:
                                assert page.evaluate(
                                    'window.firstPublished === document.querySelector("#section-1")'
                                ), "Earlier section was replaced"
                                # Glance pages show no section notes.
                                expect(page.locator(".section-takeaway")).to_have_count(
                                    0
                                )
                        # Stopping before the final save leaves the preview readable and recoverable.
                        (root / "stop").write_text("stop")
                        expect(page.locator("#generation-status")).to_contain_text(
                            "Preparation stopped"
                        )
                        expect(page.locator(".preview-notice")).to_have_count(0)
                        assert (
                            root / "browser-jobs" / (job + ".preview.json")
                        ).exists()
                        screenshot("interrupted-preview")
                        (root / "stop").unlink()
                        page.reload()
                        expect(
                            page.locator(".briefing-section[data-pending]:visible")
                        ).to_have_count(0)
                        # An update never resends sections the page already has, unless the page itself reloaded.
                        assert any(
                            item.get("changes") and "sections" not in item
                            for item in previews
                        )
                        for item in previews:
                            if item["_after"] >= 0 and item.get("changes"):
                                assert all(
                                    change["index"] >= item["_after"]
                                    for change in item["changes"]
                                )
                        # Finish in place without reloading, keeping reading position anchored (#446).
                        page.evaluate("window.__noReloadSentinel = 'alive'")
                        anchor_info = page.evaluate("""() => {
                            const secs = [...document.querySelectorAll('.briefing-section:not([hidden])')]
                                .sort((a, b) => a.getBoundingClientRect().top - b.getBoundingClientRect().top);
                            const target = secs[Math.min(1, secs.length - 1)];
                            if (!target) return null;
                            target.scrollIntoView({ behavior: 'instant', block: 'start' });
                            const topmost = [...document.querySelectorAll('.briefing-section:not([hidden])')]
                                .map(s => ({ s, rect: s.getBoundingClientRect() }))
                                .filter(({ rect }) => rect.bottom > 40 && rect.top < window.innerHeight)
                                .sort((a, b) => a.rect.top - b.rect.top)[0];
                            if (!topmost) return null;
                            return {
                                scrollY: window.scrollY,
                                name: topmost.s.querySelector('.section-name')?.textContent.trim() || '',
                                top: topmost.rect.top,
                            };
                        }""")
                        command(
                            "state",
                            "--today",
                            date,
                            f"--mark-{kind}",
                            "--session",
                            "ses_fixture",
                            "--browser-job",
                            job,
                            "--answer-file",
                            str(draft),
                            "--json",
                        )
                        (root / "stop").write_text("stop")
                        expect(page.locator(".generation-desk")).to_have_count(0)
                        expect(page.locator(".plan-chips")).to_have_count(0)
                        expect(page.locator(".briefing-tools")).to_have_count(0)
                        expect(page.locator(".preview-notice")).to_have_count(0)
                        expect(page.locator(".briefing-section")).to_have_count(
                            len(document["sections"])
                        )
                        expect(page.locator(".flexible-schedule")).to_contain_text(
                            "Synthetic untimed work"
                        )
                        expect(page.locator(".hero-meta .prepared")).to_be_visible()
                        expect(
                            page.locator(
                                '.week-picker a[aria-current="date"].is-missing'
                            )
                        ).to_have_count(0)
                        assert page.evaluate("window.__noReloadSentinel") == "alive", (
                            "Finishing generation triggered a full page reload"
                        )
                        finished_config = json.loads(
                            page.locator("#browser-config").get_attribute("data-config")
                        )
                        assert finished_config["missing"] is False
                        if anchor_info and anchor_info["scrollY"] > 2:
                            after_anchor = page.evaluate(
                                """name => {
                                    const matched = [...document.querySelectorAll('.briefing-section:not([hidden])')]
                                        .find(s => (s.querySelector('.section-name')?.textContent.trim() || '') === name);
                                    return matched ? {
                                        top: matched.getBoundingClientRect().top,
                                        scrollY: window.scrollY,
                                        maxScroll: document.documentElement.scrollHeight - window.innerHeight,
                                    } : null;
                                }""",
                                anchor_info["name"],
                            )
                            assert after_anchor is not None
                            if (
                                0
                                < after_anchor["scrollY"]
                                < after_anchor["maxScroll"] - 1
                            ):
                                assert (
                                    abs(after_anchor["top"] - anchor_info["top"]) <= 2
                                ), (anchor_info, after_anchor)
                                anchored_cases += 1
                        assert not (
                            root / "browser-jobs" / (job + ".preview.json")
                        ).exists()
                        assert (
                            len(
                                json.loads(
                                    (root / "browser-jobs/jobs.json").read_text()
                                )
                            )
                            == 1
                        )
                        assert not (root / "browser").exists()
                        assert not errors, errors
                        page.emulate_media(reduced_motion="reduce")
                        assert page.evaluate(
                            '[...document.getAnimations()].every(a => a.playState !== "running")'
                        )
                        page.evaluate(
                            "window.scrollTo({ top: 0, behavior: 'instant' })"
                        )
                        screenshot("completed-save")
                        results.append(
                            {
                                "kind": kind,
                                "width": width,
                                "partial_before_save": True,
                                "earlier_nodes_preserved": True,
                                "refresh": "pass",
                                "pause": "pass",
                                "save": "pass",
                                "model_calls": 0,
                            }
                        )
                    finally:
                        page.close()
                        server.terminate()
                        server.communicate(timeout=5)
        # Edge case (#445): when section 1 is skipped, keep sections hidden until the first ready section arrives.
        with tempfile.TemporaryDirectory(
            dir=TEMP_ROOT, prefix="gm-stream-skip-first-"
        ) as directory:
            root = Path(directory)
            (root / "profile.md").write_text(
                "secretary_language: English\ntimezone: Europe/London\ncity: London, GB\nnews_country: GB\n"
            )
            (root / "daily").mkdir()
            server = subprocess.Popen(
                [sys.executable, __file__, "--serve", directory],
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            address = (
                server.stdout.readline().strip().removeprefix("Private live viewer: ")
            )
            page = browser.new_page(
                viewport={"width": 1440, "height": 900},
                reduced_motion="reduce",
            )
            errors = []
            page.on("pageerror", lambda error: errors.append(str(error)))
            try:
                page.goto(address + "/gm")
                page.locator("#generate").click()
                expect(
                    page.get_by_role("heading", name="How did today go?")
                ).to_be_visible()
                page.get_by_text("No completion report", exact=True).click()
                page.get_by_role("button", name="Send answer").click()
                page.get_by_role("button", name="Allow once").click()
                expect(page.locator("#agent-questions")).to_be_empty()
                date = json.loads(
                    page.locator("#browser-config").get_attribute("data-config")
                )["date"]
                job = json.loads((root / "browser-jobs/jobs.json").read_text())[
                    date + ".gm"
                ]["id"]
                plan = [["nice-to-do", "Nice-to-do"], ["schedule", "Schedule"]]
                draft, plan_file = root / "draft.json", root / "plan.json"
                document = {
                    "v": 1,
                    "greeting": "Morning skip test.",
                    "opening": "Testing skipped first section.",
                    "sections": [],
                }
                draft.write_text(json.dumps(document))
                plan_file.write_text(json.dumps(plan))

                def run_stream(*args):
                    res = subprocess.run(
                        [
                            sys.executable,
                            str(REPO / "scripts/goodmorning.py"),
                            "stream",
                            "--secretary-dir",
                            directory,
                            "--job",
                            job,
                            *args,
                        ],
                        capture_output=True,
                        text=True,
                    )
                    assert res.returncode == 0, res.stdout + res.stderr

                run_stream("--answer-file", str(draft), "--plan-file", str(plan_file))
                expect(page.locator("h1")).to_have_text("Morning skip test.")
                expect(page.locator(".briefing-section")).to_have_count(0)
                run_stream("--skip-next")
                # Still no ready section: article stays empty and chip 2 becomes active.
                expect(
                    page.locator('.plan-chips li[data-section="section-1"]')
                ).to_be_hidden()
                expect(
                    page.locator('.plan-chips li[data-section="section-2"].is-working')
                ).to_have_count(1)
                expect(page.locator(".briefing-section")).to_have_count(0)
                # Now section 2 becomes ready: article reveals cleanly with section 1 hidden.
                document["sections"].append(
                    ["schedule", [["p", "No appointments today."]], "", "Schedule"]
                )
                draft.write_text(json.dumps(document))
                run_stream("--answer-file", str(draft))
                expect(page.locator("#section-2")).to_be_visible()
                expect(page.locator("#section-2")).not_to_have_attribute(
                    "data-pending", "true"
                )
                expect(page.locator("#section-1")).to_be_hidden()
                assert not errors, errors
            finally:
                page.close()
                server.terminate()
                server.communicate(timeout=5)
        assert anchored_cases > 0, (
            "Scroll anchoring was never exercised without clamping"
        )
        browser.close()
    print(
        json.dumps(
            {
                "cases": results,
                "baseline": "No section readable until completed save",
                "streaming": "First section readable while all later sections remain unresolved",
                "devices": "Chromium emulation, not physical phones",
            }
        )
    )


if __name__ == "__main__":
    if "--serve" in sys.argv:
        fixture(Path(sys.argv[-1]))
    else:
        run(Path(sys.argv[1]) if len(sys.argv) > 1 else None)
