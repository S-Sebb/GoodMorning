"""Browser checks for Account Location search, saving, live sync, chat settings, and visual layout."""

import json
import sys
import tempfile
from datetime import UTC, datetime
from pathlib import Path
from unittest.mock import patch
from urllib.parse import parse_qs, urlparse, urlsplit

from playwright.sync_api import expect, sync_playwright

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "tests"))
sys.path.insert(0, str(REPO / "src"))
from support import (
    TEMP_ROOT,
    FakeChamber,
    GatewayFixture,
    returning_viewer,
    start_server,
)

from goodmorning.runtime_files import profile_fields
from goodmorning.web import website_settings
from goodmorning.web.briefing_server import BrowserApp
from goodmorning.web.release import patch_notes

FAKE_RESULTS = {
    "Shanghai": [
        {
            "name": "Shanghai",
            "admin1": "Shanghai Municipality",
            "country": "China",
            "country_code": "CN",
            "timezone": "Asia/Shanghai",
            "latitude": 31.2222,
            "longitude": 121.4581,
            "population": 24874500,
        },
        {
            "name": "Tokyo",
            "admin1": "Tokyo",
            "country": "Japan",
            "country_code": "JP",
            "timezone": "Asia/Tokyo",
            "latitude": 35.6895,
            "longitude": 139.6917,
            "population": 9733276,
        },
    ],
    "Tokyo": [
        {
            "name": "Tokyo",
            "admin1": "Tokyo",
            "country": "Japan",
            "country_code": "JP",
            "timezone": "Asia/Tokyo",
            "latitude": 35.6895,
            "longitude": 139.6917,
            "population": 9733276,
        },
    ],
}


def fake_geocode(url, timeout=8):
    name = parse_qs(urlparse(url).query).get("name", [""])[0]
    return {"results": FAKE_RESULTS.get(name, [])}


class LocationChatChamber(FakeChamber):
    """Fake engine invoking real website_settings for location and open: location turns."""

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
                        f"loc-chat-{self.keys}",
                        {"setting": "location", "value": "Tokyo, JP"},
                    )
                )
                reply = "Done — updated your location to Tokyo, JP (Asia/Tokyo)."
            elif "OPEN_LOC_PICKER" in prompt:
                self.pending_ops.setdefault(session, []).append(
                    (f"loc-open-{self.keys}", {"setting": "open", "value": "location"})
                )
                reply = "Opening Location in Account settings."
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
            with patch("goodmorning.weather.http_get_json", side_effect=fake_geocode):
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


def no_overflow(page):
    assert not page.evaluate("document.documentElement.scrollWidth > innerWidth"), (
        "Horizontal overflow detected"
    )


def add_session_cookie(context, origin, raw_cookie):
    name, value = raw_cookie.split("=", 1)
    context.add_cookies([{"name": name, "value": value, "url": origin}])


def main():
    artifacts = (
        Path(sys.argv[1])
        if len(sys.argv) > 1
        else Path(tempfile.mkdtemp(dir=TEMP_ROOT))
    )
    artifacts.mkdir(parents=True, exist_ok=True)
    results = {}

    temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
    root = Path(temp.name)
    returning_viewer(root)
    (root / "profile.md").write_text(
        'secretary_language: "English"\n'
        'secretary_name: "Mochi"\n'
        'city: "London, England, GB"\n'
        'region: "global"\n'
        'timezone: "Europe/London"\n'
        'news_country: "GB"\n',
        encoding="utf-8",
    )
    uninit_temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
    uninit_root = Path(uninit_temp.name)
    returning_viewer(uninit_root)

    fixture = GatewayFixture()
    fixture.setUp()
    fixture.permanent()
    fixture.request(
        "/api/release/seen",
        body={"version": patch_notes()[0]["version"]},
        method="POST",
    )

    chamber = LocationChatChamber(root)
    app = BrowserApp(
        root, chamber, now=lambda: datetime(2026, 12, 14, 15, 0, tzinfo=UTC)
    )
    viewer = start_server(
        app, gateway_key=fixture.key, public_origins=("https://gm.example.test",)
    )
    (fixture.root / "backends.json").write_text(
        json.dumps({fixture.id: {"port": viewer.server_port, "key": fixture.key}})
    )

    uninit_app = BrowserApp(uninit_root, FakeChamber())
    uninit_viewer = start_server(uninit_app)

    origin = "https://gm.example.test"

    def forward(route):
        req = route.request
        parsed = urlsplit(req.url)
        target = parsed.path + ("?" + parsed.query if parsed.query else "")
        body = (
            json.loads(req.post_data)
            if req.method == "POST" and req.post_data
            else None
        )
        headers = {
            key: value
            for key, value in req.headers.items()
            if key.lower() in ("if-none-match", "content-type", "x-briefing-csrf")
        }
        status, returned, data = fixture.request(
            target, body=body, headers=headers, method=req.method
        )
        returned = {
            key: value
            for key, value in returned.items()
            if key.lower() not in ("content-length", "set-cookie", "transfer-encoding")
        }
        route.fulfill(status=status, headers=returned, body=data)

    try:
        with patch("goodmorning.weather.http_get_json", side_effect=fake_geocode):
            with sync_playwright() as pw:
                browser = pw.chromium.launch()

                # 1. Uninitialized profile hides #location-form.
                origin_u = f"http://127.0.0.1:{uninit_viewer.server_port}"
                ctx_u = browser.new_context(viewport={"width": 1440, "height": 900})
                page_u = ctx_u.new_page()
                page_u.goto(origin_u + "/chat")
                page_u.locator("#prefs-menu > summary").click()
                page_u.wait_for_timeout(400)
                expect(page_u.locator("#location-form")).to_be_hidden()
                ctx_u.close()
                results["uninitializedHidden"] = True

                # 2. Signed-in Account pop-up search, save, bilingual, visual previews & About me live sync.
                ctx = browser.new_context(viewport={"width": 1440, "height": 900})
                page = ctx.new_page()
                page.route(origin + "/**", forward)
                errors = []
                page.on("pageerror", lambda err: errors.append(str(err)))

                page.goto(origin + "/about-me")
                page.locator("#account-menu > summary").click()
                expect(page.locator("#location-form")).to_be_visible()
                expect(page.locator("#location-current")).to_have_text(
                    "London · UTC+00:00"
                )
                no_overflow(page)

                page.locator("#account-location").fill("Shanghai")
                page.locator("#location-search").click()
                expect(
                    page.locator("#location-results .location-option")
                ).to_have_count(2)
                expect(
                    page.locator("#location-results .location-option-name").first
                ).to_have_text("Shanghai, China")
                expect(
                    page.locator("#location-results .location-option-meta").first
                ).to_have_text("UTC+08:00")
                page.locator("#account-menu .menu-panel").screenshot(
                    path=str(artifacts / "desktop-soft-day.png")
                )
                page.evaluate('document.documentElement.dataset.edition = "gn"')
                page.locator("#account-menu .menu-panel").screenshot(
                    path=str(artifacts / "desktop-soft-night.png")
                )
                page.evaluate(
                    'document.documentElement.dataset.edition = "gm"; document.documentElement.dataset.style = "pixel"'
                )
                page.locator("#account-menu .menu-panel").screenshot(
                    path=str(artifacts / "desktop-pixel-day.png")
                )
                page.evaluate('document.documentElement.dataset.style = "soft"')

                page.locator("#location-results .location-option").first.click()
                expect(page.locator("#location-feedback")).to_have_text(
                    "Location saved."
                )
                expect(page.locator("#location-results")).to_be_hidden()
                expect(page.locator("#location-current")).to_have_text(
                    "Shanghai · UTC+08:00"
                )

                fields = profile_fields(root)
                assert fields["city"] == "Shanghai, CN", fields
                assert fields["region"] == "mainland-china", fields
                assert fields["timezone"] == "Asia/Shanghai", fields
                assert fields["news_country"] == "GB", fields

                expect(page.locator('[data-field="city"] .about-value')).to_have_text(
                    "Shanghai, CN"
                )
                expect(
                    page.locator('[data-field="timezone"] .about-value')
                ).to_have_text("Asia/Shanghai")

                # Bilingual zh-CN labels.
                page.locator("#website-language").select_option("zh-CN")
                expect(page.locator('label[for="account-location"]')).to_have_text(
                    "位置"
                )
                expect(page.locator("#location-search")).to_have_text("搜索")
                expect(page.locator("#location-feedback")).to_have_text("位置已保存。")
                page.locator("#account-menu .menu-panel").screenshot(
                    path=str(artifacts / "desktop-zh-cn.png")
                )
                page.locator("#website-language").select_option("en")

                # Mobile viewport check (390px) with search results open.
                page.set_viewport_size({"width": 390, "height": 844})
                page.locator("#account-location").fill("Shanghai")
                page.locator("#location-search").click()
                expect(
                    page.locator("#location-results .location-option")
                ).to_have_count(2)
                no_overflow(page)
                page.screenshot(path=str(artifacts / "mobile-soft-day.png"))

                # 3. Secretary chat: switch location & open: location focus.
                page.set_viewport_size({"width": 1440, "height": 900})
                page.goto(origin + "/chat")
                expect(page.locator("#chat-text")).to_be_enabled()
                assert page.evaluate("() => chatConfig.timezone") == "Asia/Shanghai"
                page.locator("#chat-text").fill("SWITCH_TOKYO")
                page.locator("#chat-send").click()
                expect(page.locator("#chat-messages")).to_contain_text("Tokyo, JP")
                expect(page.locator(".chat-setting-title").last).to_have_text(
                    "Location → Tokyo · UTC+09:00"
                )
                page.wait_for_function("() => chatConfig.timezone === 'Asia/Tokyo'")
                fields = profile_fields(root)
                assert fields["city"] == "Tokyo, JP", fields
                assert fields["region"] == "global", fields
                assert fields["timezone"] == "Asia/Tokyo", fields

                page.locator("#chat-text").fill("OPEN_LOC_PICKER")
                page.locator("#chat-send").click()
                expect(page.locator("#account-location")).to_be_focused()
                expect(page.locator("#location-current")).to_have_text(
                    "Tokyo · UTC+09:00"
                )

                assert not errors, errors
                ctx.close()
                browser.close()
    finally:
        viewer.shutdown()
        viewer.server_close()
        uninit_viewer.shutdown()
        uninit_viewer.server_close()
        fixture.doCleanups()
        temp.cleanup()
        uninit_temp.cleanup()

    results["savedAndSynced"] = True
    print(json.dumps(results))


if __name__ == "__main__":
    main()
