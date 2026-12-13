"""Browser checks for Account time zone dropdown, device shortcut, live sync, and chat settings.

Run locally with:
  python tests/browser/timezone.py [--shots DIR]
Uses isolated synthetic records behind a real gateway and local viewer; no model calls.
"""

import argparse
import json
import sys
import tempfile
from datetime import UTC, datetime
from pathlib import Path
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tests"))
from playwright.sync_api import expect, sync_playwright
from support import (
    TEMP_ROOT,
    FakeChamber,
    GatewayFixture,
    returning_viewer,
    start_server,
)
from test_weekly_schedule import canonical_records, make_runtime

from goodmorning.runtime_files import profile_fields, set_profile_fields
from goodmorning.web import website_settings
from goodmorning.web.briefing_server import BrowserApp
from goodmorning.web.release import patch_notes


class TimezoneChatChamber(FakeChamber):
    """Fake engine that invokes the real website_settings helper for timezone/open turns."""

    def __init__(self, runtime):
        super().__init__()
        self.idle()
        self.runtime = runtime
        self.session_messages = {}
        self.pending_ops = {}
        self.keys = 0

    def control(self, action, **parameters):
        if action == "session.send":
            session = parameters["sessionId"]
            prompt = parameters["prompt"]
            self.keys += 1
            if "SWITCH_TOKYO" in prompt:
                self.pending_ops.setdefault(session, []).append(
                    (
                        f"tz-chat-{self.keys}",
                        {"setting": "timezone", "value": "Asia/Tokyo"},
                    )
                )
                reply = "Done — switched your time zone to Tokyo (UTC+09:00). Your city and weather stayed as London."
            elif "SWITCH_LONDON" in prompt:
                self.pending_ops.setdefault(session, []).append(
                    (
                        f"tz-chat-{self.keys}",
                        {"setting": "timezone", "value": "Europe/London"},
                    )
                )
                reply = "Done — switched your time zone back to London (UTC+01:00)."
            elif "OPEN_TZ_PICKER" in prompt:
                self.pending_ops.setdefault(session, []).append(
                    (f"tz-open-{self.keys}", {"setting": "open", "value": "timezone"})
                )
                reply = "Opening the time zone picker in Account settings."
            else:
                reply = "Okay."
            self.session_messages.setdefault(session, []).extend(
                [
                    {"id": f"u{self.keys}", "role": "user", "text": prompt},
                    {"id": f"a{self.keys}", "role": "assistant", "text": reply},
                ]
            )
            return {"promptDispatched": True}
        if action == "session.messages":
            session = parameters["sessionId"]
            for key, req in self.pending_ops.pop(session, []):
                website_settings.change(self.runtime, session, key, req)
            return {
                "sessionStatus": {"type": "idle"},
                "messages": list(self.session_messages.get(session, [])),
                "more": False,
            }
        return super().control(action, **parameters)

    def request(self, path, body=None, method=None):
        if "/message?" in path:
            session = path.split("/api/session/", 1)[1].split("/", 1)[0]
            users = [
                {"id": entry["id"], "type": "user", "text": entry["text"]}
                for entry in reversed(self.session_messages.get(session, []))
                if entry["role"] == "user"
            ]
            return {"data": users[:1]}
        return super().request(path, body=body, method=method)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--shots", type=Path)
    args = parser.parse_args()
    if args.shots:
        args.shots.mkdir(parents=True, exist_ok=True)

    fixture = GatewayFixture()
    fixture.setUp()
    viewer = None
    uninit_viewer = None
    try:
        fixture.permanent()
        fixture.store.release_seen(fixture.id, patch_notes()[0]["version"])
        with tempfile.TemporaryDirectory(
            dir=TEMP_ROOT, prefix="timezone-browser-"
        ) as directory:
            root = Path(directory)
            # 1. Signed-in gateway + initialized backend
            main_dir = root / "main"
            main_dir.mkdir()
            app = make_runtime(main_dir)
            canonical_records(app.runtime)
            returning_viewer(app.runtime)
            # 2026-07-15 10:00 UTC -> 11:00 in Europe/London (day), 19:00 in Asia/Tokyo (night)
            app.now = lambda: datetime(2026, 7, 15, 10, 0, tzinfo=UTC)
            chamber = TimezoneChatChamber(app.runtime)
            app.chamber = chamber
            app.chats.chamber = chamber
            viewer = start_server(
                app,
                gateway_key=fixture.key,
                public_origins=("https://gm.example.test",),
            )
            (fixture.root / "backends.json").write_text(
                json.dumps(
                    {fixture.id: {"port": viewer.server_port, "key": fixture.key}}
                )
            )
            origin = f"http://127.0.0.1:{viewer.server_port}"

            # 2. Uninitialized local viewer (no profile.md)
            uninit_dir = root / "uninit"
            uninit_dir.mkdir()
            returning_viewer(uninit_dir)
            uninit_app = BrowserApp(uninit_dir)
            uninit_viewer = start_server(uninit_app)
            uninit_origin = f"http://127.0.0.1:{uninit_viewer.server_port}"

            browser_errors = []
            asset_errors = []

            def forward(route):
                req = route.request
                parsed = urlsplit(req.url)
                assert req.url.startswith(origin + "/"), req.url
                target = parsed.path + ("?" + parsed.query if parsed.query else "")
                body = (
                    json.loads(req.post_data)
                    if req.method == "POST" and req.post_data
                    else None
                )
                headers = {
                    key: value
                    for key, value in req.headers.items()
                    if key.lower()
                    in ("if-none-match", "content-type", "x-briefing-csrf")
                }
                status, returned, data = fixture.request(
                    target, body=body, headers=headers, method=req.method
                )
                if parsed.path.startswith("/assets/") and status not in (200, 304):
                    asset_errors.append((parsed.path, status))
                returned = {
                    key: value
                    for key, value in returned.items()
                    if key.lower()
                    not in ("content-length", "set-cookie", "transfer-encoding")
                }
                route.fulfill(status=status, headers=returned, body=data)

            def open_account(page):
                menu = page.locator("#account-menu")
                if menu.get_attribute("open") is None:
                    menu.locator("> summary").click()
                expect(page.locator("#timezone-form")).to_be_visible()

            with sync_playwright() as p:
                browser = p.chromium.launch()

                # Check uninitialized page keeps #timezone-form hidden
                ctx_u = browser.new_context(
                    viewport={"width": 1280, "height": 850}, timezone_id="Asia/Tokyo"
                )
                page_u = ctx_u.new_page()
                page_u.on("pageerror", lambda e: browser_errors.append(str(e)))
                page_u.goto(uninit_origin + "/gm")
                page_u.locator("#prefs-menu > summary").click()
                page_u.wait_for_timeout(300)
                expect(page_u.locator("#timezone-form")).to_be_hidden()
                ctx_u.close()

                # Check signed-in Account pop-up + device shortcut + live sync + bilingual + screenshots
                set_profile_fields(app.runtime, {"timezone": "Europe/London"})
                ctx = browser.new_context(
                    viewport={"width": 1280, "height": 900}, timezone_id="Asia/Tokyo"
                )
                ctx.route("**/*", forward)
                page = ctx.new_page()
                page.on("pageerror", lambda e: browser_errors.append(str(e)))

                # Desktop day Soft (/gm)
                page.goto(origin + "/gm")
                page.evaluate("document.fonts.ready")
                open_account(page)
                select = page.locator("#account-timezone")
                device_btn = page.locator("#timezone-device")
                expect(select).to_have_value("Europe/London")
                expect(device_btn).to_be_visible()
                expect(device_btn).to_have_text(
                    "Use this device’s time zone · UTC+09:00 Tokyo"
                )
                assert page.locator("#account-timezone optgroup").count() >= 10
                assert (
                    select.locator('option[value="Europe/London"]').first.text_content()
                    == "UTC+01:00 · London"
                )
                assert (
                    select.locator(
                        'option[value="Asia/Hong_Kong"]'
                    ).first.text_content()
                    == "UTC+08:00 · Hong Kong"
                )
                assert (
                    select.locator(
                        'option[value="America/Argentina/Buenos_Aires"]'
                    ).first.text_content()
                    == "UTC−03:00 · Argentina / Buenos Aires"
                )
                assert not page.evaluate(
                    "document.documentElement.scrollWidth > innerWidth"
                )
                if args.shots:
                    page.screenshot(path=str(args.shots / "desktop-soft-day.png"))

                # Desktop night Soft (/gn)
                page.goto(origin + "/gn")
                page.evaluate("document.fonts.ready")
                open_account(page)
                expect(device_btn).to_be_visible()
                if args.shots:
                    page.screenshot(path=str(args.shots / "desktop-soft-night.png"))

                # Desktop Pixel style (/gm)
                page.goto(origin + "/gm")
                page.locator("#prefs-menu > summary").click()
                page.locator(
                    '#color-scheme-form input[name="style"][value="pixel"]'
                ).check(force=True)
                expect(page.locator("html")).to_have_attribute("data-style", "pixel")
                page.evaluate("document.fonts.ready")
                open_account(page)
                expect(device_btn).to_be_visible()
                assert not page.evaluate(
                    "document.documentElement.scrollWidth > innerWidth"
                )
                if args.shots:
                    page.screenshot(path=str(args.shots / "desktop-pixel-day.png"))

                # Reset to Soft for mobile screenshots
                page.locator("#prefs-menu > summary").click()
                page.locator(
                    '#color-scheme-form input[name="style"][value="soft"]'
                ).check(force=True)
                expect(page.locator("html")).to_have_attribute("data-style", "soft")

                # Mobile day Soft, night Soft, and Pixel
                page.set_viewport_size({"width": 390, "height": 844})
                page.goto(origin + "/gm")
                page.evaluate("document.fonts.ready")
                open_account(page)
                expect(device_btn).to_be_visible()
                assert not page.evaluate(
                    "document.documentElement.scrollWidth > innerWidth"
                )
                if args.shots:
                    page.screenshot(path=str(args.shots / "mobile-soft-day.png"))

                page.goto(origin + "/gn")
                page.evaluate("document.fonts.ready")
                open_account(page)
                expect(device_btn).to_be_visible()
                if args.shots:
                    page.screenshot(path=str(args.shots / "mobile-soft-night.png"))

                page.goto(origin + "/gm")
                page.locator("#prefs-menu > summary").click()
                page.locator(
                    '#color-scheme-form input[name="style"][value="pixel"]'
                ).check(force=True)
                expect(page.locator("html")).to_have_attribute("data-style", "pixel")
                page.evaluate("document.fonts.ready")
                open_account(page)
                expect(device_btn).to_be_visible()
                assert not page.evaluate(
                    "document.documentElement.scrollWidth > innerWidth"
                )
                if args.shots:
                    page.screenshot(path=str(args.shots / "mobile-pixel-day.png"))

                # Reset to Soft desktop for zh-CN, legacy-zone, feedback, and live-sync checks
                page.locator("#prefs-menu > summary").click()
                page.locator(
                    '#color-scheme-form input[name="style"][value="soft"]'
                ).check(force=True)
                page.set_viewport_size({"width": 1280, "height": 900})

                # Live translation to zh-CN + screenshot
                page.goto(origin + "/gm")
                page.evaluate("document.fonts.ready")
                open_account(page)
                page.locator("#website-language").select_option("zh-CN")
                expect(page.locator("html")).to_have_attribute("lang", "zh-CN")
                expect(page.locator('label[for="account-timezone"]')).to_have_text(
                    "时区"
                )
                expect(device_btn).to_have_text("使用此设备的时区 · UTC+09:00 Tokyo")
                assert (
                    page.locator("#account-timezone optgroup").first.get_attribute(
                        "label"
                    )
                    == "常用时区"
                )
                if args.shots:
                    page.screenshot(path=str(args.shots / "desktop-zh-cn.png"))

                # Switch back to English
                page.locator("#website-language").select_option("en")
                expect(page.locator("html")).to_have_attribute("lang", "en")

                # One-click "Use this device's time zone" saves, updates data-zone, hides button + feedback screenshot
                device_btn.click()
                expect(page.locator("#timezone-feedback")).to_have_text(
                    "Time zone saved."
                )
                expect(select).to_have_value("Asia/Tokyo")
                expect(device_btn).to_be_hidden()
                expect(page.locator("body")).to_have_attribute(
                    "data-zone", "Asia/Tokyo"
                )
                assert profile_fields(app.runtime)["timezone"] == "Asia/Tokyo"
                if args.shots:
                    page.screenshot(path=str(args.shots / "desktop-feedback.png"))

                # Legacy saved zone (US/Eastern) stays visible & selectable and can switch cleanly
                set_profile_fields(app.runtime, {"timezone": "US/Eastern"})
                page.goto(origin + "/gm")
                open_account(page)
                expect(select).to_have_value("US/Eastern")
                assert (
                    page.locator("#account-timezone optgroup").first.get_attribute(
                        "label"
                    )
                    == "Current time zone"
                )
                assert (
                    select.locator('option[value="US/Eastern"]').text_content()
                    == "UTC−04:00 · US / Eastern"
                )
                device_btn.click()
                expect(select).to_have_value("Asia/Tokyo")
                assert (
                    page.locator("#account-timezone optgroup").first.get_attribute(
                        "label"
                    )
                    == "Common time zones"
                )

                # Unresolvable saved zone stays visible without a leading "·" and switches cleanly
                set_profile_fields(app.runtime, {"timezone": "Legacy/Unknown"})
                page.goto(origin + "/chat")
                open_account(page)
                expect(select).to_have_value("Legacy/Unknown")
                assert (
                    select.locator('option[value="Legacy/Unknown"]').text_content()
                    == "Legacy / Unknown"
                )
                device_btn.click()
                expect(select).to_have_value("Asia/Tokyo")

                # Intl normalization matches legacy browser IDs (e.g. America/Indianapolis -> America/Indiana/Indianapolis)
                set_profile_fields(app.runtime, {"timezone": "Europe/London"})
                ctx_alias = browser.new_context(
                    viewport={"width": 1280, "height": 900},
                    timezone_id="America/Indianapolis",
                )
                ctx_alias.route("**/*", forward)
                page_alias = ctx_alias.new_page()
                page_alias.on("pageerror", lambda e: browser_errors.append(str(e)))
                page_alias.goto(origin + "/gm")
                open_account(page_alias)
                expect(page_alias.locator("#timezone-device")).to_have_text(
                    "Use this device’s time zone · UTC−04:00 Indiana / Indianapolis"
                )
                page_alias.locator("#timezone-device").click()
                expect(page_alias.locator("#account-timezone")).to_have_value(
                    "America/Indiana/Indianapolis"
                )
                ctx_alias.close()
                set_profile_fields(app.runtime, {"timezone": "Asia/Tokyo"})

                # Selecting another zone on /about-me updates displayed time zone live (untouched about_me.py)
                page.goto(origin + "/about-me")
                tz_about = page.locator(
                    '#about-day .about-row:has([data-ui-text="Time zone"]) .about-value'
                )
                expect(tz_about).to_have_text("Asia/Tokyo")
                open_account(page)
                select.select_option("America/New_York")
                expect(page.locator("#timezone-feedback")).to_have_text(
                    "Time zone saved."
                )
                expect(tz_about).to_have_text("America/New_York")
                expect(device_btn).to_be_visible()

                # Live timezone sync on /schedule refreshes theme & view immediately
                set_profile_fields(app.runtime, {"timezone": "Europe/London"})
                page.goto(origin + "/schedule")
                expect(page.locator("html")).to_have_attribute("data-edition", "gm")
                open_account(page)
                select.select_option("Asia/Tokyo")
                expect(page.locator("#timezone-feedback")).to_have_text(
                    "Time zone saved."
                )
                expect(page.locator("html")).to_have_attribute("data-edition", "gn")

                # Secretary chat: timezone switch renders receipt, flips theme, updates history timestamps + screenshots
                set_profile_fields(app.runtime, {"timezone": "Europe/London"})
                page.clock.set_system_time(datetime(2026, 7, 15, 10, 0, tzinfo=UTC))
                page.goto(origin + "/chat")
                expect(page.locator("html")).to_have_attribute("data-edition", "gm")
                page.locator("#chat-text").fill(
                    "Please switch my timezone to Tokyo SWITCH_TOKYO"
                )
                page.locator("#chat-send").click()
                setting_card = page.locator(".chat-setting").last
                expect(setting_card.locator(".chat-setting-title")).to_have_text(
                    "Time zone → UTC+09:00 · Tokyo"
                )
                expect(setting_card.locator(".chat-setting-result")).to_have_text(
                    "Done."
                )
                expect(page.locator("html")).to_have_attribute("data-edition", "gn")
                if args.shots:
                    page.wait_for_timeout(450)
                    page.screenshot(path=str(args.shots / "chat-receipt-night.png"))

                # History timestamp live-updates when switching back to Europe/London (day theme)
                history_time = page.locator("#chat-history .history-time").first
                expect(history_time).to_be_visible()
                tokyo_time = history_time.text_content()
                page.locator("#chat-text").fill(
                    "Switch my timezone back to London SWITCH_LONDON"
                )
                page.locator("#chat-send").click()
                expect(
                    page.locator(".chat-setting").last.locator(".chat-setting-title")
                ).to_have_text("Time zone → UTC+01:00 · London")
                expect(page.locator("html")).to_have_attribute("data-edition", "gm")
                expect(history_time).not_to_have_text(tokyo_time)
                if args.shots:
                    page.wait_for_timeout(450)
                    page.screenshot(path=str(args.shots / "chat-receipt-day.png"))

                open_account(page)
                expect(select).to_have_value("Europe/London")
                expect(device_btn).to_be_visible()
                # Close account menu, then test open: timezone from chat
                page.locator("#account-menu .settings-close").click()
                expect(page.locator("#account-menu")).not_to_have_attribute("open", "")
                page.locator("#chat-text").fill("Open timezone picker OPEN_TZ_PICKER")
                page.locator("#chat-send").click()
                expect(page.locator("#account-menu")).to_have_attribute("open", "")
                expect(page.locator("#account-timezone")).to_be_focused()
                expect(
                    page.locator(".chat-setting").last.locator(".chat-setting-title")
                ).to_have_text("Open → Time zone")
                expect(
                    page.locator(".chat-setting").last.locator(".chat-setting-result")
                ).to_have_text("Done.")

                ctx.close()
                browser.close()

            assert not asset_errors, asset_errors
            assert not browser_errors, browser_errors
            print(
                json.dumps(
                    {
                        "modelCalls": 0,
                        "browserErrors": 0,
                        "assetErrors": 0,
                        "accountDropdown": True,
                        "legacySavedZone": True,
                        "deviceTimezoneShortcut": True,
                        "liveSyncAboutMeScheduleChat": True,
                        "chatSettingsTimezoneAndOpen": True,
                        "shots": str(args.shots) if args.shots else None,
                    }
                )
            )
    finally:
        if viewer:
            viewer.shutdown()
            viewer.server_close()
        if uninit_viewer:
            uninit_viewer.shutdown()
            uninit_viewer.server_close()
        fixture.doCleanups()


if __name__ == "__main__":
    main()
