"""Optional real-browser weekly schedule checks, using only a synthetic runtime.

python tests/browser/schedule.py --screenshots ~/scratch/GoodMorning/<issue>/schedule-shots
python tests/browser/schedule.py --preview --port 18791
"""

import argparse
import base64
import re
import sys
import tempfile
from datetime import UTC, datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from support import TEMP_ROOT, returning_viewer, start_server
from test_weekly_schedule import canonical_records, make_runtime

from goodmorning.calendar.calendar_store import CalendarStore
from goodmorning.records.inbox_store import InboxStore
from goodmorning.records.task_store import TaskStore
from goodmorning.web.briefing_server import serve_live


def check(app, url, shots, canonical=False):
    from playwright.sync_api import expect, sync_playwright

    with sync_playwright() as playwright:
        browser = playwright.chromium.launch()
        page = browser.new_page(viewport={"width": 1440, "height": 1050})
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.goto(url + "/schedule")
        expect(page.locator(".schedule-day")).to_have_count(7)
        expect(page.locator(".schedule-day.is-today")).to_have_count(1)
        expect(page.locator("#schedule-status")).to_contain_text("Checked at")
        expect(page.locator("#schedule-refresh")).to_be_enabled()
        assert page.locator("#schedule-refresh svg").bounding_box()["width"] == 18
        expect(page.locator(".schedule-info-panel")).to_be_hidden()
        if canonical:
            expect(page.locator(".schedule-event.is-tbc")).to_have_count(1)
            expect(page.locator(".schedule-event.is-tbc")).to_contain_text("TBC")
            # The project is a tag: only its name shows, and screen readers still hear "Project:".
            project = page.locator(".task-project").first
            expect(project).to_have_text("Project: Atlas")
            assert project.locator(".visually-hidden").bounding_box()["width"] <= 1
            expect(page.locator(".task-deadline")).to_contain_text("Due: Fri, Oct 16")
            expect(page.locator(".schedule-task.is-partial")).to_contain_text(
                "First baseline compared."
            )
            expect(page.locator(".schedule-task.is-blocked")).to_contain_text(
                "Awaiting lab approval."
            )
            # A deadline is a marker on its due day, never a workday.
            expect(
                page.get_by_text("Deadline only, not a workday", exact=True)
            ).to_have_count(1)
            # The week shows a short tag; the full explanation is the icon's tooltip and the day view's text.
            deadline_day = page.locator("#day-2026-10-16")
            expect(deadline_day.locator(".task-marker.is-short")).to_have_text(
                "Deadline"
            )
            expect(deadline_day.locator(".task-marker.is-long")).to_be_hidden()
            expect(deadline_day.locator(".task-icon.is-deadline")).to_have_attribute(
                "title", "Deadline · no workday assigned"
            )
            # Notes leave the week grid for the row's tooltip.
            partial = page.locator(".schedule-task.is-partial")
            expect(partial.locator(".task-detail")).to_be_hidden()
            expect(partial).to_have_attribute(
                "title", re.compile("First baseline compared.")
            )
            # Every to-do's icon loads.
            for icon in page.locator(".task-icon").all():
                icon_url = icon.evaluate(
                    "el => getComputedStyle(el).backgroundImage.slice(5, -2)"
                )
                assert icon_url.startswith("data:image/svg+xml;base64,"), icon_url[:60]
                assert page.evaluate(
                    "async url => { const image = new Image(); image.src = url; await image.decode(); return image.naturalWidth; }",
                    icon_url,
                ), icon_url[:60]
            # Done work steps back: faded, a thin strike-through, no tags or notes.
            done = page.locator(".schedule-grid .schedule-task.is-done").first
            assert done.evaluate("el => getComputedStyle(el).opacity") == "0.55"
            assert (
                done.locator(".task-title").evaluate(
                    "el => getComputedStyle(el).textDecorationLine"
                )
                == "line-through"
            )
            for tag in done.locator("small").all():
                expect(tag).to_be_hidden()
        # Only lists with something in them get a heading; a day with nothing saved says so once.
        for day in page.locator(".schedule-day").all():
            events, tasks = (
                day.locator(".schedule-event").count(),
                day.locator(".schedule-task").count(),
            )
            expect(day.locator(".schedule-calendar h4")).to_have_count(
                1 if events else 0
            )
            expect(day.locator(".schedule-work h4")).to_have_count(1 if tasks else 0)
            expect(day.get_by_text("Nothing saved", exact=True)).to_have_count(
                0 if events or tasks else 1
            )
        # The calendar icon sits beside the heading.
        icon = base64.b64encode(
            (
                Path(__file__).resolve().parents[2]
                / "assets/web/icons/desk-schedule.svg"
            ).read_bytes()
        ).decode()
        assert icon in page.locator(".schedule-date").evaluate(
            'el => getComputedStyle(el, "::before").backgroundImage'
        )
        # Routine metadata stays in the details menu.
        visible_text = page.locator("main").inner_text()
        assert "Europe/London" not in visible_text
        assert "completed" not in visible_text and "Checked at" not in visible_text
        expect(
            page.locator(".schedule-guide, .schedule-summary, .schedule-intro")
        ).to_have_count(0)
        page.get_by_label("Schedule details", exact=True).click()
        expect(page.locator(".schedule-info-panel")).to_be_visible()
        expect(page.locator(".schedule-info-panel")).to_contain_text("Europe/London")
        expect(page.locator(".schedule-info-panel")).not_to_contain_text(
            "awaits review"
        )
        expect(page.locator(".schedule-info-panel")).not_to_contain_text(
            "provider sync"
        )
        page.keyboard.press("Escape")
        expect(page.locator(".schedule-info-panel")).to_be_hidden()
        if shots:
            page.locator("summary.schedule-icon").blur()
            page.screenshot(
                path=str(shots / "schedule-calm-desktop.png"), full_page=True
            )
        assert (
            page.locator(".schedule-grid").evaluate(
                'element => getComputedStyle(element).gridTemplateColumns.split(" ").length'
            )
            == 7
        )
        assert not page.evaluate("document.documentElement.scrollWidth > innerWidth")

        def aligned_work():
            tops = page.locator(".schedule-work").evaluate_all(
                "nodes => nodes.map(node => node.getBoundingClientRect().top)"
            )
            assert len(tops) == 7 and max(tops) - min(tops) < 1, tops
            return tops[0]

        initial_work_top = aligned_work()
        page.locator(".schedule-event summary").first.click()
        expect(page.locator(".schedule-event").first).to_have_attribute("open", "")
        expanded_work_top = aligned_work()
        assert expanded_work_top > initial_work_top, (
            initial_work_top,
            expanded_work_top,
        )
        if canonical:
            inbox = InboxStore(app.runtime, write=True)
            try:
                store = TaskStore(inbox)
                parcel = next(
                    t for t in store.all() if t["title"] == "Pick up a parcel"
                )
                store.mutate(
                    parcel["id"],
                    parcel["revision"],
                    {"status": "done", "confirmed_completion": True},
                    "ses_synthetic",
                    "parcel-done",
                    app.now().isoformat(),
                )
            finally:
                inbox.close()
        else:
            daily = app.runtime / "daily/2026-10-13.md"
            daily.write_text(daily.read_text().replace("[ ] Pick up", "[x] Pick up"))
        page.locator("#schedule-refresh").click()
        expect(page.locator(".schedule-task.is-done")).to_have_count(2)
        expect(page.locator(".schedule-event").first).to_have_attribute("open", "")
        if shots:
            page.screenshot(path=str(shots / "schedule-desktop.png"), full_page=True)
        for offset in range(1, 4):
            page.get_by_role("link", name="Previous week", exact=True).click()
            expect(page).to_have_url(url + f"/schedule?week={-offset}")
        expect(page).to_have_url(url + "/schedule?week=-3")
        expect(
            page.get_by_role("link", name="Previous week", exact=True)
        ).to_have_count(0)
        page.get_by_role("link", name="This week", exact=True).click()
        expect(page).to_have_url(url + "/schedule")
        for offset in range(1, 4):
            page.get_by_role("link", name="Next week", exact=True).click()
            expect(page).to_have_url(url + f"/schedule?week={offset}")
        expect(page).to_have_url(url + "/schedule?week=3")
        expect(page.get_by_role("link", name="Next week", exact=True)).to_have_count(0)
        page.go_back()
        expect(page.locator(".schedule-range")).to_contain_text("2 weeks ahead")
        # The range names both months and reads at body size in the main text colour.
        expect(page.locator(".schedule-range")).to_contain_text("Oct 26–Nov 1")
        expect(page.locator(".schedule-range")).to_have_css("font-size", "16px")
        assert page.locator(".schedule-range").evaluate(
            'node => getComputedStyle(node).color === getComputedStyle(node.closest(".schedule-date")).color'
        )
        page.get_by_role("link", name="This week", exact=True).click()
        page.locator("#prefs-menu summary").click()
        page.locator("#website-language").select_option("zh-CN")
        expect(page.locator("h1")).to_have_text("2026年10月")
        expect(page.locator(".schedule-range")).to_have_text("10月12日–18日")
        expect(page.locator(".schedule-event").first).to_contain_text("Team check-in")
        page.locator("#prefs-menu summary").click()
        page.locator("#schedule-refresh").click()
        expect(page.locator("#schedule-status")).to_contain_text("已检查")
        if canonical:
            expect(page.locator(".schedule-event.is-tbc")).to_contain_text("时间待确认")
            expect(page.locator(".task-progress").first).to_contain_text("部分完成")
        page.set_viewport_size({"width": 820, "height": 1180})
        expect(page.locator(".schedule-grid")).to_have_css(
            "grid-template-columns", re.compile(r"^[\d.]+px [\d.]+px$")
        )
        assert not page.evaluate("document.documentElement.scrollWidth > innerWidth")
        page.set_viewport_size({"width": 390, "height": 844})
        expect(page.locator(".schedule-grid")).to_have_css(
            "grid-template-columns", re.compile(r"^[\d.]+px$")
        )
        expect(page.locator(".schedule-day-strip")).to_be_visible()
        assert not page.evaluate("document.documentElement.scrollWidth > innerWidth")
        # Phone week controls sit over the sky decoration, so they need their own backing.
        for control in page.locator(".week-arrow, .current-week").all():
            assert (
                control.evaluate("node => getComputedStyle(node).backgroundColor")
                != "rgba(0, 0, 0, 0)"
            )
        page.get_by_label("日程详情", exact=True).click()
        expect(page.locator(".schedule-info-panel")).to_be_visible()
        assert page.locator(".schedule-info-panel").bounding_box()["x"] >= 0
        page.keyboard.press("Escape")
        page.locator("summary.schedule-icon").blur()
        if shots:
            page.screenshot(path=str(shots / "schedule-mobile-zh.png"), full_page=True)
        page.locator(".schedule-day-strip a").nth(1).click()
        expect(page.locator(".schedule-day.is-today")).to_be_in_viewport()
        app.now = lambda: datetime(2026, 10, 13, 21, tzinfo=UTC)
        page.locator("#schedule-refresh").click()
        expect(page.locator("html")).to_have_attribute("data-edition", "gn")
        if shots:
            page.evaluate(
                "new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))"
            )
            page.evaluate(
                "Promise.all(document.getAnimations().map(animation => animation.finished.catch(() => {})))"
            )
            page.screenshot(
                path=str(shots / "schedule-mobile-night.png"), full_page=True
            )
        app.now = lambda: datetime(
            2026, 10, 18, 23, 30, tzinfo=UTC
        )  # Monday 00:30 is still Sunday's night.
        page.locator("#schedule-refresh").click()
        expect(page.locator(".schedule-day.is-today")).to_have_attribute(
            "id", "day-2026-10-18"
        )
        app.now = lambda: datetime(2026, 10, 19, 3, tzinfo=UTC)
        page.locator("#schedule-refresh").click()
        expect(page.locator(".schedule-day.is-today")).to_have_attribute(
            "id", "day-2026-10-19"
        )
        # A refresh failure retains the existing readable week.
        page.route("**/api/schedule?*", lambda route: route.abort())
        page.locator("#schedule-refresh").click()
        expect(page.locator("#schedule-error")).to_be_visible()
        expect(page.locator(".schedule-day")).to_have_count(7)
        page.unroute("**/api/schedule?*")
        # Real timer behavior: visible records change after the minute check.
        page.clock.install()
        app.now = lambda: datetime(2026, 10, 13, 12, tzinfo=UTC)
        page.locator("#schedule-refresh").click()
        expect(page.locator("#schedule-error")).to_be_empty()
        store = CalendarStore(str(app.runtime / "calendar.sqlite"))
        store.add(
            {
                "subject": "Saved after opening",
                "start": "2026-10-13T15:00:00+01:00",
                "end": "2026-10-13T16:00:00+01:00",
            }
        )
        store.close()
        page.locator(".schedule-event summary").first.focus()
        page.clock.fast_forward(60001)
        expect(
            page.locator(".schedule-event").filter(has_text="Saved after opening")
        ).to_have_count(1)
        expect(page.locator(".schedule-event summary").first).to_be_focused()
        page.get_by_label("日程详情", exact=True).click()
        page.clock.fast_forward(60001)
        expect(page.locator(".schedule-info-panel")).to_be_visible()
        expect(page.locator("#schedule-status")).to_contain_text("已检查")
        page.keyboard.press("Escape")
        # Simulated visibility events exercise the same hidden/return guards.
        checks = []
        page.on(
            "request",
            lambda request: (
                checks.append(request.url) if "/api/schedule?" in request.url else None
            ),
        )
        page.evaluate(
            'Object.defineProperty(document, "hidden", {configurable: true, get: () => true}); document.dispatchEvent(new Event("visibilitychange"))'
        )
        page.clock.fast_forward(120001)
        assert not checks, checks
        page.evaluate(
            'Object.defineProperty(document, "hidden", {configurable: true, get: () => false}); document.dispatchEvent(new Event("visibilitychange"))'
        )
        expect(page.locator("#schedule-refresh")).to_be_enabled()
        assert len(checks) == 1, checks
        page.set_viewport_size({"width": 320, "height": 700})
        expect(page.locator(".schedule-grid")).to_have_css(
            "grid-template-columns", re.compile(r"^[\d.]+px$")
        )
        assert not page.evaluate("document.documentElement.scrollWidth > innerWidth")
        # A quieter presentation must not hide actual source failures.
        calendar = app.runtime / "calendar.sqlite"
        original = calendar.read_bytes()
        calendar.write_bytes(b"not a SQLite calendar")
        page.locator("#schedule-refresh").click()
        expect(page.locator(".schedule-warning")).to_be_visible()
        expect(page.locator(".schedule-task")).not_to_have_count(0)
        calendar.write_bytes(original)
        page.locator("#schedule-refresh").click()
        expect(page.locator(".schedule-warning")).to_have_count(0)
        assert not errors, errors
        browser.close()
        # Server-rendered navigation remains useful without JavaScript.
        browser = playwright.chromium.launch()
        page = browser.new_page(java_script_enabled=False)
        page.goto(url + "/schedule")
        expect(page.locator(".schedule-day")).to_have_count(7)
        page.get_by_label("日程详情", exact=True).click()
        expect(page.locator(".schedule-info-panel")).to_be_visible()
        expect(page.locator("#schedule-status")).to_contain_text("已检查")
        page.get_by_label("日程详情", exact=True).click()
        page.get_by_role("link", name="下一周", exact=True).click()
        expect(page).to_have_url(url + "/schedule?week=1")
        browser.close()


def check_ticks(app, url, shots):
    """Tap a to-do done, undo, tap again later, and keep the old mark on a conflict."""
    from playwright.sync_api import expect, sync_playwright

    with sync_playwright() as playwright:
        browser = playwright.chromium.launch()
        context = browser.new_context(
            viewport={"width": 1440, "height": 1050},
            **(
                {
                    "record_video_dir": str(shots),
                    "record_video_size": {"width": 1440, "height": 1050},
                }
                if shots
                else {}
            ),
        )
        page = context.new_page()
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.clock.install()
        page.goto(url + "/schedule")
        parcel = page.get_by_role(
            "button", name="Mark “Pick up a parcel” done", exact=True
        )
        expect(parcel).to_be_enabled()
        # Future days and deadline markers have no tap target.
        expect(
            page.locator(
                "#day-2026-10-15 button.task-tick, #day-2026-10-16 button.task-tick"
            )
        ).to_have_count(0)
        parcel.click()
        notice = page.locator("#schedule-notice")
        expect(notice).to_contain_text("Marked “Pick up a parcel” done.")
        expect(
            page.get_by_role(
                "button", name="Mark “Pick up a parcel” not done", exact=True
            )
        ).to_be_visible()
        if shots:
            page.screenshot(path=str(shots / "tick-1-done-with-undo.png"))
        notice.get_by_role("button", name="Undo", exact=True).click()
        expect(notice).to_be_empty()
        expect(
            page.get_by_role("button", name="Mark “Pick up a parcel” done", exact=True)
        ).to_be_visible()
        if shots:
            page.screenshot(path=str(shots / "tick-2-undone.png"))
        # Partial work ticked done, then ticked back after the notice has gone: Partial and its note return.
        methods = page.locator(".schedule-task").filter(has_text="Draft the methods")
        expect(methods).to_have_class(re.compile("is-partial"))
        methods.get_by_role("button").click()
        expect(methods).to_have_class(re.compile("is-done"))
        expect(notice).to_contain_text("Marked “Draft the methods” done.")
        if shots:
            page.screenshot(path=str(shots / "tick-3-partial-ticked-done.png"))
        page.clock.fast_forward(6500)
        expect(notice).to_be_empty()
        methods.get_by_role(
            "button", name="Mark “Draft the methods” not done", exact=True
        ).click()
        # The row keeps its place until the notice ends; then Partial and its note return.
        expect(notice).to_contain_text("Marked “Draft the methods” not done.")
        page.clock.fast_forward(5500)
        expect(methods).to_have_class(re.compile("is-partial"))
        expect(methods).to_contain_text("First baseline compared.")
        if shots:
            page.screenshot(path=str(shots / "tick-4-ticked-back-to-partial.png"))
        # The day view: the whole row ticks, the mark flips in place and the count follows at once.
        # The row stays put until the 5-second Undo ends, then sinks under "Done".
        page.get_by_role("link", name="Day", exact=True).click()
        expect(page.locator(".day-wrap")).to_have_count(1)
        progress = page.locator(".tl-progress")
        expect(progress).to_have_text("0 of 3 done")
        row = page.get_by_role(
            "checkbox", name="Pick up a parcel", checked=False, exact=True
        )
        top = row.bounding_box()["y"]
        row.click()
        expect(notice).to_contain_text("Marked “Pick up a parcel” done.")
        expect(progress).to_have_text("1 of 3 done")
        expect(page.locator(".tl-bar")).to_have_attribute("aria-valuenow", "1")
        parcel_row = page.locator(".tl-item").filter(has_text="Pick up a parcel")
        expect(parcel_row).to_have_class(re.compile("is-done"))
        if shots:
            page.screenshot(path=str(shots / "tick-day-view.png"))
        page.locator(
            "#schedule-refresh"
        ).click()  # A check during the notice must not move it.
        page.clock.fast_forward(3000)
        assert abs(parcel_row.bounding_box()["y"] - top) < 1
        page.clock.fast_forward(2500)
        expect(notice).to_be_empty()
        expect(page.locator(".tl-done .tl-item")).to_contain_text(["Pick up a parcel"])
        assert parcel_row.bounding_box()["y"] > top
        page.get_by_role(
            "checkbox", name="Pick up a parcel", checked=True, exact=True
        ).click()
        expect(notice).to_contain_text("Marked “Pick up a parcel” not done.")
        notice.get_by_role("button", name="Undo", exact=True).click()
        expect(notice).to_be_empty()
        expect(progress).to_have_text("1 of 3 done")
        page.get_by_role(
            "checkbox", name="Pick up a parcel", checked=True, exact=True
        ).click()
        expect(notice).to_contain_text("Marked “Pick up a parcel” not done.")
        page.clock.fast_forward(5500)
        expect(page.locator(".tl-done")).to_have_count(0)
        # A slow Undo answers after a second tick: it fixes its own row and leaves the newer notice
        # and the held rows alone. The ticked row keeps its note, so nothing below it moves.
        page.get_by_role(
            "checkbox", name="Pick up a parcel", checked=False, exact=True
        ).click()
        expect(notice).to_contain_text("Marked “Pick up a parcel” done.")
        held = []
        page.route(
            "**/api/schedule/tick",
            lambda route: held.append(route) if not held else route.continue_(),
        )
        notice.get_by_role("button", name="Undo", exact=True).click()
        while not held:
            page.wait_for_timeout(50)
        rows = page.locator(".tl-item")
        place = "rows => rows.map(row => row.getBoundingClientRect().top)"
        tops = rows.evaluate_all(place)
        page.get_by_role(
            "checkbox", name="Draft the methods", checked=False, exact=True
        ).click()
        expect(notice).to_contain_text("Marked “Draft the methods” done.")
        assert rows.evaluate_all(place) == tops
        held[0].continue_()
        expect(
            page.get_by_role(
                "checkbox", name="Pick up a parcel", checked=False, exact=True
            )
        ).to_be_visible()
        expect(progress).to_have_text("1 of 3 done")
        expect(notice).to_contain_text("Marked “Draft the methods” done.")
        page.locator("#schedule-refresh").click()
        page.clock.fast_forward(3000)
        expect(page.locator(".tl-done")).to_have_count(0)
        page.clock.fast_forward(2500)
        expect(notice).to_be_empty()
        expect(page.locator(".tl-done .tl-item")).to_contain_text(["Draft the methods"])
        page.unroute("**/api/schedule/tick")
        # The last tick, from the keyboard, folds every row away; the fold's button takes the focus.
        open_ticks = page.locator(".tl-list:not(.tl-done) button.task-tick")
        *others, last = open_ticks.all()
        for button in others:
            button.click()
        last.focus()
        page.keyboard.press("Enter")
        expect(progress).to_have_text("All done for today")
        saving = page.locator("button.task-tick[data-pending]")
        expect(saving).to_have_count(0)
        # The keyboard is still on that row, so its Undo stays past 5 seconds, giving Tab time to reach it.
        page.clock.fast_forward(6500)
        expect(notice.get_by_role("button", name="Undo", exact=True)).to_be_visible()
        page.clock.fast_forward(10000)
        expect(notice).to_be_empty()
        expect(page.locator("button.tl-done-head")).to_be_focused()
        page.keyboard.press("Enter")
        for button in page.locator(".tl-done button.task-tick").all():
            button.click()
        expect(saving).to_have_count(0)
        page.clock.fast_forward(5500)
        expect(progress).to_have_text("0 of 3 done")
        expect(page.locator(".tl-done")).to_have_count(0)
        page.get_by_role("link", name="Week", exact=True).click()
        expect(page.locator(".schedule-day")).to_have_count(7)
        # Saved elsewhere since the page loaded: the save is refused and the row keeps its mark.
        inbox = InboxStore(app.runtime, write=True)
        try:
            store = TaskStore(inbox)
            blocked = next(
                t for t in store.all() if t["title"] == "Request the dataset"
            )
            store.mutate(
                blocked["id"],
                blocked["revision"],
                {"detail": "Ask the lab manager."},
                "ses_synthetic",
                "elsewhere",
                app.now().isoformat(),
            )
        finally:
            inbox.close()
        dataset = page.locator(".schedule-task").filter(has_text="Request the dataset")
        dataset.get_by_role("button").click()
        expect(page.locator("#schedule-error")).to_have_text(
            "Couldn’t save — this task changed since the page loaded. Refresh and try again."
        )
        expect(page.locator("#schedule-error")).to_be_in_viewport()
        expect(dataset).to_have_class(re.compile("is-blocked"))
        expect(dataset.get_by_role("button")).to_have_text("○")
        expect(notice).to_be_empty()
        if shots:
            page.screenshot(path=str(shots / "tick-5-conflict.png"))
        page.route("**/api/schedule/tick", lambda route: route.abort())
        page.locator("#schedule-refresh").click()
        expect(page.locator("#schedule-error")).to_be_empty()
        parcel.click()
        expect(page.locator("#schedule-error")).to_have_text(
            "Couldn’t save. Check your connection and try again."
        )
        expect(parcel).to_have_text("○")
        page.unroute("**/api/schedule/tick")
        page.locator("#prefs-menu summary").click()
        page.locator("#website-language").select_option("zh-CN")
        expect(
            page.get_by_role("button", name="标记“Pick up a parcel”为完成", exact=True)
        ).to_be_visible()
        assert not errors, errors
        context.close()
        browser.close()
        # Without JavaScript the marks stay visible but cannot be used.
        browser = playwright.chromium.launch()
        page = browser.new_page(java_script_enabled=False)
        page.goto(url + "/schedule")
        expect(page.locator("button.task-tick").first).to_be_disabled()
        expect(page.locator("button.task-tick:enabled")).to_have_count(0)
        browser.close()


def check_day(url, canonical):
    from playwright.sync_api import expect, sync_playwright

    with sync_playwright() as playwright:
        browser = playwright.chromium.launch()
        page = browser.new_page(viewport={"width": 1440, "height": 1050})
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.goto(url + "/schedule")
        expect(page.locator(".schedule-day")).to_have_count(7)
        page.get_by_role("link", name="Day", exact=True).click()
        expect(page).to_have_url(url + "/schedule?view=day")
        expect(page.locator("h1")).to_have_text("Tuesday, October 13")
        expect(page.locator(".schedule-day")).to_have_count(0)
        expect(page.locator(".focus-panel")).to_have_count(2)
        expect(page.get_by_role("link", name="Day", exact=True)).to_have_attribute(
            "aria-current", "true"
        )
        expect(page.locator(".day-event.is-past")).to_contain_text("Ended")
        # Desktop: Schedule and To-dos side by side, the schedule at least as wide, and a gutter
        # on the right that keeps "Ask your secretary" off the rows.
        schedule, todos = (
            page.locator(name).bounding_box()
            for name in (".day-schedule", ".day-todos")
        )
        assert (
            abs(schedule["y"] - todos["y"]) < 1 and schedule["width"] >= todos["width"]
        ), (schedule, todos)
        launcher = page.locator("#quick-chat-launcher").bounding_box()
        assert todos["x"] + todos["width"] <= launcher["x"], (todos, launcher)
        expect(page.locator(".day-earlier")).to_be_hidden()
        expect(page.locator(".day-jump")).to_be_hidden()
        page.get_by_role("link", name="Next day", exact=True).click()
        expect(page).to_have_url(url + "/schedule?view=day&day=1")
        expect(page.locator(".schedule-range")).to_contain_text("Tomorrow")
        expect(page.locator(".day-event")).to_contain_text("Quiet working block")
        page.go_back()
        expect(page.locator(".schedule-range")).to_contain_text("Today")
        # The last view used in this browser reopens from the plain Schedule link.
        page.goto(url + "/schedule")
        expect(page).to_have_url(url + "/schedule?view=day")
        page.get_by_role("link", name="Week", exact=True).click()
        expect(page).to_have_url(url + "/schedule?week=0")
        expect(page.locator(".schedule-day")).to_have_count(7)
        page.goto(url + "/schedule")
        expect(page).to_have_url(url + "/schedule")
        expect(page.locator(".schedule-day")).to_have_count(7)
        # Phones always open on Day, whatever view was used last, without changing the wider screen's.
        page.set_viewport_size({"width": 390, "height": 844})
        page.goto(url + "/schedule")
        expect(page).to_have_url(url + "/schedule?view=day")
        page.get_by_role("link", name="Week", exact=True).click()
        expect(page).to_have_url(url + "/schedule?week=0")
        page.goto(url + "/schedule")
        expect(page).to_have_url(url + "/schedule?view=day")
        page.set_viewport_size({"width": 1440, "height": 1050})
        page.goto(url + "/schedule")
        expect(page).to_have_url(url + "/schedule")
        expect(page.locator(".schedule-day")).to_have_count(7)
        page.goto(url + "/schedule?view=day")
        page.set_viewport_size({"width": 390, "height": 844})
        # Phones: Schedule first, the date between the day arrows, ended events folded away and
        # a chip that jumps to the checklist.
        expect(page.locator(".day-wrap")).to_have_css(
            "grid-template-columns", re.compile(r"^[\d.]+px$")
        )
        expect(page.locator(".day-current-date")).to_have_text("Today · Tue, Oct 13")
        assert (
            page.locator(".day-schedule").bounding_box()["y"]
            < page.locator(".day-todos").bounding_box()["y"]
        )
        expect(page.locator(".day-event.is-past")).to_be_hidden()
        page.get_by_role("button", name="Earlier today · 1").click()
        expect(page.locator(".day-event.is-past")).to_be_visible()
        jump = page.locator(".day-jump")
        # A legacy plan's rows can't be ticked, so then the chip names the list without a count.
        expect(jump).to_have_text("To-dos · 0 of 3 ↓" if canonical else "To-dos ↓")
        jump.click()
        expect(page.locator("#day-todos")).to_be_in_viewport()
        assert page.locator(".schedule-mode").bounding_box()["width"] > 300
        assert not page.evaluate("document.documentElement.scrollWidth > innerWidth")
        assert not errors, errors
        browser.close()


def timed_records(root):
    """Timed and untimed routines, to-dos and a habit for today (#395), on top of the canonical records."""
    from test_weekly_schedule import NOW

    from goodmorning.records.custom_store import CustomStore

    daily = {
        "timezone": "Europe/London",
        "repeat": {"interval_days": 1, "start": "2026-10-01"},
    }
    inbox = InboxStore(root, write=True)
    try:
        for key, fields in {
            "stretch": {"title": "Stretch", "time_of_day": "08:00", **daily},
            "vitamins": {"title": "Take vitamins", **daily},
            "bank": {
                "title": "Call the bank",
                "planned_date": "2026-10-13",
                "time_of_day": "afternoon",
            },
            "pharmacy": {
                "title": "Collect the prescription",
                "planned_date": "2026-10-13",
                "time_of_day": "17:30",
            },
        }.items():
            inbox.mutate(
                "add",
                {"kind": "todo", "raw": fields["title"], "task": fields},
                "ses_synthetic",
                key,
                NOW.isoformat(),
            )
    finally:
        inbox.close()
    custom = CustomStore(root, write=True)
    try:
        custom.add(
            {
                "title": "Walk the dog",
                "timezone": "Europe/London",
                "time_of_day": "evening",
                "policy": {
                    "base": "interval_days",
                    "interval_days": 1,
                    "start": "2026-10-01",
                    "anchor": "fixed",
                    "miss_policy": "fixed",
                },
            },
            "ses_synthetic",
            "walk",
            NOW.isoformat(),
        )
    finally:
        custom.close()


def check_times(url, shots):
    """Times of day lead each timed row's second line, and timed rows come first, on desktop and phone in both languages."""
    from playwright.sync_api import expect, sync_playwright

    order = [
        "Stretch",
        "Call the bank",
        "Collect the prescription",
        "Walk the dog",
        "Take vitamins",
    ]
    labels = {
        "en": ["08:00", "In the afternoon", "17:30", "In the evening"],
        "zh-CN": ["08:00", "下午", "17:30", "晚上"],
    }
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch()
        page = browser.new_page(viewport={"width": 1440, "height": 1050})
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        for language in ("en", "zh-CN"):
            if language == "zh-CN":
                page.locator("#prefs-menu summary").click()
                page.locator("#website-language").select_option("zh-CN")
            for name, size in (("desktop", (1440, 1050)), ("phone", (390, 1400))):
                page.set_viewport_size({"width": size[0], "height": size[1]})
                page.goto(url + "/schedule?view=day")
                rows = page.locator("#day-todos .tl-list:not(.tl-done) .tl-item")
                titles = rows.locator(".task-title").all_inner_texts()
                assert titles[: len(order)] == order, titles
                expect(rows.locator(".tl-meta > .tl-time:first-child")).to_have_text(
                    labels[language]
                )
                # Untimed rows keep their old look.
                expect(rows.nth(4).locator(".tl-time")).to_have_count(0)
                assert not page.evaluate(
                    "document.documentElement.scrollWidth > innerWidth"
                )
                if shots:
                    page.locator("#day-todos").screenshot(
                        path=str(shots / f"times-{name}-{language}.png")
                    )
        assert not errors, errors
        browser.close()


def check_top_bar(url):
    """Every page puts the top bar exactly where Morning does, so nothing moves when switching pages."""
    from playwright.sync_api import sync_playwright

    boxes = """() => [...document.querySelectorAll('.toolbar-row, .toolbar-row > *, .masthead, .wordmark, .edition-switch, .edition-link')]
        .map(node => { const box = node.getBoundingClientRect(); return [node.tagName, node.id, box.x, box.y, box.width, box.height]; })"""
    # 701-1000 px is where the tablet header rules switch over.
    widths = [1440, 900, 390, 320, *range(701, 1001, 60), 1000]
    failures = []
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch()
        page = browser.new_page()
        for width in widths:
            page.set_viewport_size({"width": width, "height": 900})
            measured = {}
            for path in ("/gm", "/gn", "/schedule", "/letters", "/chat", "/about-me"):
                # The What's new button arrives after load and shifts the settings button.
                page.goto(url + path, wait_until="networkidle")
                measured[path] = page.evaluate(boxes)
            failures += [
                (
                    width,
                    path,
                    [
                        pair
                        for pair in zip(measured["/gm"], boxes_)
                        if pair[0] != pair[1]
                    ][:2],
                )
                for path, boxes_ in measured.items()
                if boxes_ != measured["/gm"]
            ]
        browser.close()
    assert not failures, failures


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--screenshots", type=Path)
    parser.add_argument("--preview", action="store_true")
    parser.add_argument("--port", type=int, default=18791)
    parser.add_argument(
        "--canonical",
        action="store_true",
        help="Check task-store v2, occurrence reports and TBC drafts",
    )
    args = parser.parse_args()
    if args.screenshots:
        args.screenshots.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as temporary:
        app = make_runtime(Path(temporary))
        if args.canonical:
            canonical_records(app.runtime)
        returning_viewer(app.runtime)
        if args.preview:
            serve_live(app, args.port)
        else:
            if args.canonical:
                with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as ticks:
                    tick_app = make_runtime(Path(ticks))
                    canonical_records(tick_app.runtime)
                    returning_viewer(tick_app.runtime)
                    server = start_server(tick_app)
                    try:
                        check_ticks(
                            tick_app,
                            f"http://127.0.0.1:{server.server_port}",
                            args.screenshots,
                        )
                    finally:
                        server.shutdown()
            if args.canonical:
                with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as times:
                    times_app = make_runtime(Path(times))
                    canonical_records(times_app.runtime)
                    timed_records(times_app.runtime)
                    returning_viewer(times_app.runtime)
                    server = start_server(times_app)
                    try:
                        check_times(
                            f"http://127.0.0.1:{server.server_port}", args.screenshots
                        )
                    finally:
                        server.shutdown()
            server = start_server(app)
            try:
                check_top_bar(f"http://127.0.0.1:{server.server_port}")
                check_day(f"http://127.0.0.1:{server.server_port}", args.canonical)
                check(
                    app,
                    f"http://127.0.0.1:{server.server_port}",
                    args.screenshots,
                    args.canonical,
                )
                print(
                    "Schedule browser checks passed (top bar, day view, desktop, mobile, Chinese, refresh, bounds, no JavaScript"
                    + (", ticking, times of day" if args.canonical else "")
                    + ")."
                )
            finally:
                server.shutdown()


if __name__ == "__main__":
    main()
