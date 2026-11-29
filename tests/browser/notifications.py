"""Per-device notification settings and Account device controls through the real gateway with synthetic
accounts; no push service or model is contacted (one browser gets a stubbed push subscription)."""

import base64
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from urllib.parse import urlsplit

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import ec
from playwright.sync_api import expect, sync_playwright

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "tests"))
from support import TEMP_ROOT


def settings_applied(page, menu, settings, playwright, artifacts):
    """Changes the secretary prepared run through the real pop-ups: page ones in order once the reply
    ends, and linking, unlinking and signing out only on a real tap. The transcript and the one-time
    claim are stubbed; every control and route behind them is the real gateway's."""
    chat = "b" * 32
    menu(page, "notify")
    with page.expect_response("**/api/push/subscribe"):
        page.locator("#notification-device").click()
    expect(page.locator("#notification-choices")).to_be_visible()
    api = playwright.request.new_context(
        base_url=settings["gateway"],
        extra_http_headers={
            "Host": "sec.language.test",
            "X-Forwarded-Proto": "https",
            "X-Real-IP": "192.0.2.3",
        },
    )
    pairing = api.post("/api/app/pair", data={"label": "Pixel 8"}).json()

    def request(seq, name, value):
        return {
            "id": f"action:setting:{seq}",
            "role": "assistant",
            "kind": "action",
            "text": "",
            "from_turn": "mine",
            "action": {
                "operation": "requested",
                "target": "setting",
                "setting": name,
                "value": value,
                "seq": seq,
                "state": "open",
            },
        }

    changes = [
        request(1, "night_scheme", "city-lights"),
        request(2, "style", "pixel"),
        request(3, "notifications", {"gm": True, "gm_time": "06:45"}),
        request(4, "link_phone", pairing["code"]),
        request(5, "unlink_phone", "workphone galaxy"),
        request(6, "sign_out", True),
    ]
    status = {
        "mode": "secretary",
        "state": "running",
        "label": "Working",
        "language": "en",
        "forms": [],
        "permissions": [],
        "messages": [
            {"id": "u", "role": "user", "text": "Please", "turn": "mine"},
            *changes,
        ],
    }
    claims, token = [], {}

    def claim(route):
        seq = int(route.request.url.split("/settings/")[1].split("/")[0])
        claims.append(seq)
        entry = changes[seq - 1]["action"]
        sent = json.loads(route.request.post_data)
        # Taps alone claim linking, unlinking and signing out, always with this page's token.
        assert sent == {
            "setting": entry["setting"],
            "page": token["page"],
            "tap": seq >= 4,
        }, sent
        route.fulfill(
            json={
                "claimed": True,
                "seq": seq,
                "setting": entry["setting"],
                "value": entry["value"],
            }
        )

    page.route(f"**/api/chats/{chat}", lambda route: route.fulfill(json=status))
    page.route("**/settings/*/claim", claim)
    page.goto(f"https://sec.language.test/chat?id={chat}")
    token["page"] = page.evaluate("goodmorningSettings.page")
    expect(page.locator("#chat-status")).to_contain_text("working")
    page.evaluate("goodmorningSettings.remember('mine')")
    page.evaluate("pollChat()")
    page.wait_for_timeout(600)
    assert claims == [], claims  # Nothing runs while the reply is still being written.
    status["state"] = "idle"
    page.evaluate("pollChat()")
    card = lambda seq: page.locator(
        f'[data-message="action:setting:{seq}"] .chat-setting'
    )
    for seq in (1, 2, 3):
        expect(card(seq).locator(".chat-setting-result")).to_have_text(
            "Done on this device.", timeout=20000
        )
    assert page.evaluate(
        "[document.documentElement.dataset.nightScheme, document.documentElement.dataset.style]"
    ) == ["city-lights", "pixel"]
    expect(page.locator("#notification-form input[name=gm_time]")).to_have_value(
        "06:45"
    )
    assert claims == [1, 2, 3], claims  # Taps alone claim the rest.
    # Another tab of the same browser sees the cards but never their buttons.
    other = page.context.new_page()
    other.route(f"**/api/chats/{chat}", lambda route: route.fulfill(json=status))
    other.route("**/settings/*/claim", claim)
    other.goto(f"https://sec.language.test/chat?id={chat}")
    other_card = other.locator('[data-message="action:setting:6"] .chat-setting')
    expect(other_card.locator(".chat-setting-result")).to_have_text(
        "Not changed. Ask again here, or use the pop-up."
    )
    expect(other.locator(".chat-setting-confirm:visible")).to_have_count(0)
    other.close()
    expect(card(1).locator(".chat-setting-title")).to_have_text(
        "Night color scheme → City Lights"
    )
    # A script's click is not the user's tap.
    link = card(4).locator(".chat-setting-confirm")
    expect(link).to_have_text(f"Link this phone ({pairing['code']})")
    link.evaluate("button => button.click()")
    page.wait_for_timeout(500)
    assert 4 not in claims
    with page.expect_response("**/api/app/link") as linked:
        link.click()
    assert linked.value.status == 200, linked.value.json()
    expect(card(4).locator(".chat-setting-result")).to_have_text("Done.", timeout=15000)
    # Case, spacing and a unique part of the name find the phone.
    rows = page.locator("#app-links li")
    before = rows.count()
    with page.expect_response("**/api/app/unlink") as unlinked:
        card(5).locator(".chat-setting-confirm").click()
    assert unlinked.value.status == 200
    expect(card(5).locator(".chat-setting-result")).to_have_text("Done.", timeout=15000)
    expect(rows).to_have_count(before - 1)
    page.screenshot(path=str(artifacts / "settings-cards-1440.png"))
    expect(card(6).locator(".chat-setting-confirm")).to_have_text(
        "Sign out of this browser"
    )
    card(6).locator(".chat-setting-confirm").click()
    expect(page).to_have_url("https://sec.language.test/login", timeout=15000)
    api.dispose()


def main():
    artifacts = Path(sys.argv[1])
    artifacts.mkdir(parents=True, exist_ok=True, mode=0o700)
    with tempfile.TemporaryDirectory(dir=TEMP_ROOT, prefix="gm-notify-") as directory:
        process = subprocess.Popen(
            [
                sys.executable,
                str(REPO / "tests/browser/language.py"),
                "--serve",
                directory,
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        try:
            while True:
                line = process.stdout.readline()
                if line.startswith("{"):
                    settings = json.loads(line)
                    break
                if not line:
                    raise RuntimeError("Synthetic gateway fixture did not start.")
            errors, push = [], []
            with sync_playwright() as playwright:
                browser = playwright.chromium.launch(
                    channel="chromium"
                )  # The headless shell has no notifications.

                def context(width, **options):
                    result = browser.new_context(
                        viewport={"width": width, "height": 900},
                        reduced_motion="reduce",
                        **options,
                    )

                    def forward(route):
                        parsed = urlsplit(route.request.url)
                        if parsed.path.startswith("/api/push"):
                            push.append((route.request.method, parsed.path))
                        headers = {
                            **route.request.all_headers(),
                            "Host": parsed.hostname,
                            "X-Forwarded-Proto": "https",
                            "X-Real-IP": "192.0.2.1",
                        }
                        response = route.fetch(
                            url=settings["gateway"]
                            + parsed.path
                            + ("?" + parsed.query if parsed.query else ""),
                            headers=headers,
                            max_redirects=0,
                        )
                        route.fulfill(response=response)

                    result.route("https://*.language.test/**", forward)
                    return result

                owner = context(390)
                owner.grant_permissions(
                    ["notifications"], origin="https://sec.language.test"
                )
                page = owner.new_page()
                page.on("pageerror", lambda error: errors.append(str(error)))
                page.goto("https://sec.language.test/login")
                page.locator("input[name=username]").fill("alice")
                page.locator("#password-password").fill("a1alice-temporary")
                with page.expect_response("**/api/auth/login") as signed:
                    page.locator("#account-form button[type=submit]").click()
                assert signed.value.status == 200, signed.value.json()
                expect(page).not_to_have_url("https://sec.language.test/login")
                expect(
                    page.get_by_role("heading", name="Change password", exact=True)
                ).to_be_visible()
                expect(page.locator("#site-patch-note")).to_be_visible()
                page.locator("#patch-note-dismiss").click()
                expect(page.locator("#site-patch-note")).to_be_hidden()
                page.locator("input[name=current]").fill("a1alice-temporary")
                expect(page.locator("input[name=current]")).to_have_value(
                    "a1alice-temporary"
                )
                page.locator("input[name=replacement]").fill("a1alice-permanent")
                page.locator("input[name=repeat]").fill("a1alice-permanent")
                with page.expect_response("**/api/auth/password") as changed:
                    page.locator("#account-form button[type=submit]").click()
                assert changed.value.status == 200, changed.value.json()
                expect(page.locator("#chat-compose")).to_be_visible()

                def menu(page, name):
                    if page.locator(f"#{name}-menu").get_attribute("open") is None:
                        page.locator(f"#{name}-menu > summary").click()
                    return page.locator(f"#{name}-menu")

                # Notifications has its own header button and pop-up; Appearance, Phones and Account hold the rest.
                settings_menu = menu(page, "notify")
                form = page.locator("#notification-form")
                expect(form).to_be_visible()
                expect(page.locator("#notification-status")).to_have_text(
                    "Notifications are off for this device."
                )
                expect(page.locator("#notification-device")).to_have_text(
                    "Turn on for this device"
                )
                expect(
                    page.locator("#notification-choices")
                ).to_be_hidden()  # Choices appear once this device is on.
                assert settings_menu.locator("#website-language").count() == 0
                assert settings_menu.locator("#color-scheme-form").count() == 0
                page.screenshot(
                    path=str(artifacts / "settings-390.png"), full_page=True
                )

                # This browser has no push service: turning on fails clearly and leaves no subscription.
                page.locator("#notification-device").click()
                expect(page.locator("#notification-feedback")).to_have_text(
                    "Notifications could not be turned on for this device. Try again later."
                )
                expect(page.locator("#notification-device")).to_have_text(
                    "Turn on for this device"
                )
                assert page.evaluate(
                    "navigator.serviceWorker.getRegistration('/').then(async value => !value || !await value.pushManager.getSubscription())"
                )
                assert ("POST", "/api/push/subscribe") not in push

                account = menu(page, "account")
                assert account.locator("#color-scheme-form").count() == 0
                for part in ("#language-form", "#sign-out"):
                    expect(account.locator(part)).to_be_visible()
                expect(
                    page.locator("#notification-devices")
                ).to_be_hidden()  # No device gets notifications yet.
                phones = menu(page, "phones")
                # The pop-up holds only linking; the download is on the briefing pages' app card (#422).
                expect(phones.locator(".app-download")).to_have_count(0)
                code = phones.locator("#app-link-code")
                code.press_sequentially("abcd")
                expect(code).to_have_value("ABCD-")  # The dash follows the first four.
                code.press("Backspace")
                expect(code).to_have_value("ABCD")
                code.fill("")
                page.evaluate("""() => { const input = document.querySelector('#app-link-code'); const data = new DataTransfer();
                    data.setData('text/plain', ' abcd 2345\\n'); input.focus();
                    input.dispatchEvent(new ClipboardEvent('paste', {clipboardData: data, bubbles: true, cancelable: true})); }""")
                if code.input_value() == "":
                    code.press_sequentially(
                        " abcd 2345"
                    )  # Headless Chromium ignores synthetic pastes; typing takes the same path.
                expect(code).to_have_value("ABCD-2345")
                page.screenshot(path=str(artifacts / "account-390.png"), full_page=True)

                # Only the linked app shows the theme of its widgets in Appearance; a browser does not.
                expect(page.locator("#widget-theme-form")).to_be_hidden()
                api = playwright.request.new_context(
                    base_url=settings["gateway"],
                    extra_http_headers={
                        "Host": "sec.language.test",
                        "X-Forwarded-Proto": "https",
                        "X-Real-IP": "192.0.2.2",
                    },
                )
                # A 29-character name with no spaces, which pairing accepts, has to wrap in Linked phones.
                pairing = api.post(
                    "/api/app/pair", data={"label": "WORKPHONEGALAXYZFOLDSEVENXMAX"}
                ).json()
                code.fill(pairing["code"])
                with page.expect_response("**/api/app/link") as linked:
                    phones.locator("#app-link-form button[type=submit]").click()
                assert linked.value.status == 200, linked.value.json()
                phone = api.get(
                    "/api/app/pair",
                    headers={"X-GoodMorning-Pairing": pairing["secret"]},
                ).json()
                # A long unbroken phone name wraps beside Unlink, which stays inside the list.
                unlink = phones.locator("#app-links li button")
                expect(unlink).to_be_visible(
                    timeout=10000
                )  # The page polls every 3 seconds.
                for width in (390, 1280):
                    page.set_viewport_size({"width": width, "height": 900})
                    boxes = phones.locator("#app-links").evaluate(
                        "list => [list, list.querySelector('li > span'), list.querySelector('li button')].map(e => e.getBoundingClientRect().toJSON())"
                    )
                    row, name, button = boxes
                    assert (
                        name["right"] <= button["left"]
                        and button["right"] <= row["right"]
                    ), (width, boxes)
                page.set_viewport_size({"width": 390, "height": 900})
                app_context = context(
                    390,
                    storage_state=owner.storage_state(),
                    user_agent=f"Mozilla/5.0 (Linux; Android 15) GoodMorningApp/30 GoodMorningLink/{phone['id']}",
                )
                app = app_context.new_page()
                app.on("pageerror", lambda error: errors.append(str(error)))
                app.goto("https://sec.language.test/chat")
                theme = menu(app, "prefs").locator("#widget-theme")
                expect(theme).to_have_value("clock")
                with app.expect_response("**/api/app/widgets") as saved:
                    theme.select_option("phone")
                assert saved.value.status == 200, saved.value.json()
                expect(app.locator("#widget-theme-feedback")).to_have_text(
                    "Widget theme saved. Widgets change when you leave the app."
                )
                app.locator("#widget-theme-form").screenshot(
                    path=str(artifacts / "widget-theme-390.png")
                )
                assert (
                    api.get(
                        "/api/app/sync?after=0",
                        headers={"X-GoodMorning-App": phone["token"]},
                    ).json()["appearance"]["widgets"]
                    == "phone"
                )
                app.reload()
                expect(menu(app, "prefs").locator("#widget-theme")).to_have_value(
                    "phone"
                )
                app_context.close()
                api.dispose()
                code = page.locator("#app-link-code")

                # The app's "Link in GoodMorning" opens a page with the code to confirm.
                page.goto("https://sec.language.test/chat?link=wxyz2345")
                expect(page.locator("#phones-menu")).to_have_attribute("open", "")
                expect(page.locator("#app-link-code")).to_have_value("WXYZ-2345")
                expect(page.locator("#app-link-feedback")).to_have_text(
                    "Check that this code matches the app, then tap Link phone."
                )
                assert "?link=" not in page.url

                account = menu(page, "account")
                account.locator("#website-language").select_option("zh-CN")
                expect(page.locator("#notification-form h3")).to_have_text("通知")
                page.reload()
                menu(page, "notify")
                expect(page.locator("#notification-status")).to_have_text(
                    "这台设备上的通知已关闭。"
                )
                page.screenshot(
                    path=str(artifacts / "settings-390-zh.png"), full_page=True
                )
                menu(page, "account").locator("#website-language").select_option("en")

                # A second browser with a (stubbed) push subscription turns on and keeps its own choices.
                key = (
                    ec.generate_private_key(ec.SECP256R1())
                    .public_key()
                    .public_bytes(
                        serialization.Encoding.X962,
                        serialization.PublicFormat.UncompressedPoint,
                    )
                )
                p256dh = base64.urlsafe_b64encode(key).rstrip(b"=").decode()
                desktop_context = context(1440)
                desktop_context.grant_permissions(
                    ["notifications"], origin="https://sec.language.test"
                )
                desktop_context.add_init_script(
                    """(() => {
                    const subscription = {endpoint: 'https://fcm.googleapis.com/fcm/send/browser-test',
                        toJSON() { return {endpoint: this.endpoint, keys: {p256dh: '%s', auth: 'MDEyMzQ1Njc4OWFiY2RlZg'}}; },
                        async unsubscribe() { localStorage.removeItem('subscribed'); return true; }};
                    PushManager.prototype.subscribe = async () => { localStorage.setItem('subscribed', '1'); return subscription; };
                    PushManager.prototype.getSubscription = async () => localStorage.getItem('subscribed') ? subscription : null;
                    // The test blocks and unblocks notifications as a browser's site settings would.
                    const permission = new EventTarget();
                    Object.defineProperty(Notification, 'permission', {get: () => localStorage.getItem('blocked') ? 'denied' : 'granted'});
                    Object.defineProperty(permission, 'state', {get: () => Notification.permission});
                    const query = navigator.permissions.query.bind(navigator.permissions);
                    navigator.permissions.query = async request => request.name === 'notifications' ? permission : query(request);
                    window.notificationPermission = permission;
                })();"""
                    % p256dh
                )
                desktop = desktop_context.new_page()
                desktop.on("pageerror", lambda error: errors.append(str(error)))
                desktop.goto("https://sec.language.test/login")
                desktop.locator("input[name=username]").fill("alice")
                desktop.locator("#password-password").fill("a1alice-permanent")
                desktop.locator("#account-form button[type=submit]").click()
                expect(desktop.locator("#chat-compose")).to_be_visible()
                menu(desktop, "notify")
                with desktop.expect_response("**/api/push/subscribe") as subscribed:
                    desktop.locator("#notification-device").click()
                assert subscribed.value.status == 200, subscribed.value.json()
                expect(desktop.locator("#notification-status")).to_have_text(
                    "Notifications are on for this device."
                )
                expect(desktop.locator("#notification-choices")).to_be_visible()
                for name in ("briefing", "waiting", "chat", "events", "gm", "gn"):
                    expect(
                        desktop.locator(f"#notification-form input[name={name}]")
                    ).to_be_checked()
                expect(desktop.locator("#notification-lead")).to_have_value("15")
                expect(
                    desktop.locator("#notification-form input[name=gm_time]")
                ).to_have_value("07:00")
                expect(
                    desktop.locator("#notification-form input[name=gn_time]")
                ).to_have_value("21:00")
                desktop.locator("#notification-choices").screenshot(
                    path=str(artifacts / "reminders-1440.png")
                )
                with desktop.expect_response("**/api/push/settings") as saved:
                    desktop.locator("#notification-form input[name=chat]").uncheck()
                assert saved.value.status == 200
                with desktop.expect_response("**/api/push/settings") as saved:
                    desktop.locator("#notification-lead").select_option("30")
                assert saved.value.status == 200
                # A reminder turned off keeps its time; another time saves as soon as it is complete.
                with desktop.expect_response("**/api/push/settings") as saved:
                    desktop.locator("#notification-form input[name=gm]").uncheck()
                assert saved.value.status == 200
                expect(
                    desktop.locator("#notification-form input[name=gm_time]")
                ).to_be_disabled()
                with desktop.expect_response("**/api/push/settings") as saved:
                    desktop.locator("#notification-form input[name=gn_time]").fill(
                        "22:30"
                    )
                assert (
                    saved.value.status == 200
                    and saved.value.json()["settings"]["gn_time"] == "22:30"
                )
                desktop.reload()
                menu(desktop, "notify")
                expect(
                    desktop.locator("#notification-form input[name=chat]")
                ).not_to_be_checked()
                expect(desktop.locator("#notification-lead")).to_have_value("30")
                expect(
                    desktop.locator("#notification-form input[name=gm]")
                ).not_to_be_checked()
                expect(
                    desktop.locator("#notification-form input[name=gm_time]")
                ).to_have_value("07:00")
                expect(
                    desktop.locator("#notification-form input[name=gm_time]")
                ).to_be_disabled()
                expect(
                    desktop.locator("#notification-form input[name=gn_time]")
                ).to_have_value("22:30")
                # Blocked in the browser, this device's choices are a disabled warning; other devices stay listed and usable.
                desktop.evaluate("localStorage.setItem('blocked', '1')")
                for language in ("en", "zh-CN"):
                    if language == "zh-CN":
                        menu(desktop, "account").locator(
                            "#website-language"
                        ).select_option(language)
                    desktop.reload()
                    menu(desktop, "notify")
                    expect(desktop.locator("#notification-status")).to_have_text(
                        re.compile("blocked" if language == "en" else "拦截")
                    )
                    for scheme, script in (
                        (
                            "light",
                            "Object.assign(document.documentElement.dataset, {edition: 'gm', style: 'soft', dayScheme: 'warm'})",
                        ),
                        (
                            "dark",
                            "Object.assign(document.documentElement.dataset, {edition: 'gn', style: 'pixel', nightScheme: 'grass-block'})",
                        ),
                    ):
                        desktop.evaluate(script)
                        for width in (390, 1280):
                            desktop.set_viewport_size({"width": width, "height": 900})
                            desktop.screenshot(
                                path=str(
                                    artifacts
                                    / f"blocked-{language}-{scheme}-{width}.png"
                                )
                            )
                menu(desktop, "account").locator("#website-language").select_option(
                    "en"
                )
                desktop.set_viewport_size({"width": 1440, "height": 900})
                desktop.reload()
                menu(desktop, "notify")
                status = desktop.locator("#notification-status")
                expect(status).to_have_class(re.compile("notification-warning"))
                expect(desktop.locator("#notification-device")).to_be_hidden()
                expect(desktop.locator("#notification-choices")).to_have_attribute(
                    "disabled", ""
                )
                for control in (
                    "input[name=briefing]",
                    "input[name=gn_time]",
                    "#notification-lead",
                ):
                    expect(
                        desktop.locator(f"#notification-form {control}")
                    ).to_be_disabled()
                expect(
                    desktop.locator("#notification-device-list li button")
                ).to_be_enabled()
                # Allowing them again brings the choices back without a reload; a reminder that is off keeps its time off.
                desktop.evaluate(
                    "localStorage.removeItem('blocked'); notificationPermission.dispatchEvent(new Event('change'))"
                )
                expect(status).to_have_text("Notifications are on for this device.")
                expect(status).not_to_have_class(re.compile("notification-warning"))
                expect(desktop.locator("#notification-choices")).not_to_have_attribute(
                    "disabled", ""
                )
                expect(
                    desktop.locator("#notification-form input[name=gn_time]")
                ).to_be_enabled()
                expect(
                    desktop.locator("#notification-form input[name=gm_time]")
                ).to_be_disabled()
                # Saved choices filled in after loading are not unsent text: the update button refreshes without asking.
                dialogs = []
                desktop.on(
                    "dialog",
                    lambda dialog: (dialogs.append(dialog.message), dialog.dismiss()),
                )
                with desktop.expect_event("domcontentloaded"):
                    desktop.evaluate(
                        "document.querySelector('#update-refresh').click()"
                    )
                assert dialogs == [], dialogs
                devices = menu(desktop, "notify").locator(
                    "#notification-device-list li"
                )
                expect(devices).to_have_count(1)
                expect(devices.first).to_contain_text("Chrome on Linux (this device)")
                desktop.screenshot(path=str(artifacts / "account-1440.png"))

                # The first browser is still off, sees the other device in Account and turns it off from there.
                page.reload()
                menu(page, "notify")
                expect(page.locator("#notification-status")).to_have_text(
                    "Notifications are off for this device."
                )
                account = menu(page, "notify")
                expect(account.locator("#notification-device-list li")).to_have_count(1)
                expect(
                    account.locator("#notification-device-list li").first
                ).to_contain_text("Chrome on Linux")
                with page.expect_response("**/api/push/unsubscribe") as removed:
                    account.locator("#notification-device-list li button").click()
                assert removed.value.status == 200
                expect(account.locator("#notification-devices")).to_be_hidden()
                desktop.reload()
                menu(desktop, "notify")
                expect(desktop.locator("#notification-status")).to_have_text(
                    "Notifications are off for this device."
                )
                settings_applied(desktop, menu, settings, playwright, artifacts)
                browser.close()
            assert errors == [], errors
            print(
                json.dumps(
                    {
                        "modelCalls": 0,
                        "pushServiceContacted": False,
                        "choicesPerDevice": True,
                        "briefingReminderTimes": True,
                        "accountTurnsOtherDevicesOff": True,
                        "failedTurnOnLeavesNoWorker": True,
                        "linkCodeFormatted": True,
                        "linkCodePrefilled": True,
                        "widgetThemeInApp": True,
                        "workerHasNoFetchHandler": True,
                        "bilingual": True,
                        "blockedShowsWarning": True,
                        "widths": [390, 1440],
                        "pageErrors": 0,
                    }
                )
            )
        finally:
            process.terminate()
            process.wait(timeout=10)


if __name__ == "__main__":
    main()
