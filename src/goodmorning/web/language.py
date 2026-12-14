"""English/Chinese interface text. User-authored content is never translated here."""

import html
import json
import re
from contextvars import ContextVar
from datetime import date as Date
from html.parser import HTMLParser

from goodmorning.paths import WEB_ASSETS

from . import color_schemes

LANGUAGES = {"en": "English", "zh-CN": "Simplified Chinese"}
CURRENT = ContextVar("website_language", default="en")
CATALOG = json.loads((WEB_ASSETS / "translations.json").read_text())
# Most literal text first, so "Ask {name} to change this" wins over "Ask {name}".
PATTERNS = [
    (
        source,
        re.compile(
            "^" + re.sub(r"\\\{([a-z]+)\\\}", r"(?P<\1>.+?)", re.escape(source)) + "$"
        ),
    )
    for source in sorted(
        (key for key in CATALOG if "{" in key),
        key=lambda key: -len(re.sub(r"\{[a-z]+\}", "", key)),
    )
]


def language(value):
    if not isinstance(value, str) or value not in LANGUAGES:
        raise ValueError("Choose English or Simplified Chinese")
    return value


def current():
    return CURRENT.get()


def reply_language(value):
    return LANGUAGES[language(value)]


def text(source, *, lang=None, **values):
    selected = language(lang) if lang is not None else current()
    translated = CATALOG.get(source, source) if selected == "zh-CN" else source
    if values:
        return translated.format(**values)
    if selected == "zh-CN" and source not in CATALOG:
        for key, pattern in PATTERNS:
            match = pattern.fullmatch(source)
            if match:
                return CATALOG[key].format(**match.groupdict())
    return translated


def ui(source, **values):
    original = source.format(**values) if values else source
    return (
        '<bdi lang="'
        + current()
        + '" data-ui-text="'
        + html.escape(original, quote=True)
        + '">'
        + html.escape(text(source, **values))
        + "</bdi>"
    )


def day_text(day, *, full=False, reference=None):
    """Month-first dates; the year appears only when it differs from the reference day's."""
    value = Date.fromisoformat(day)
    year = bool(reference) and value.year != Date.fromisoformat(reference[:10]).year
    if current() == "zh-CN":
        return (
            (f"{value.year}年" if year else "")
            + f"{value.month}月{value.day}日 "
            + ["周一", "周二", "周三", "周四", "周五", "周六", "周日"][value.weekday()]
        )
    label = f"{value:%A}, {value:%B} {value.day}" if full else short_day(value)
    return label + (f", {value.year}" if year else "")


def short_day(value):
    """English dates read month first everywhere: Tue, Oct 13."""
    return f"{value:%a}, {value:%b} {value.day}"


def human_dates(text, reference=None):
    """Show stored ISO dates (and date-times) the way the rest of the page writes dates."""

    def replace(match):
        try:
            label = day_text(match[1], reference=reference)
        except ValueError:
            return match[0]
        return label + (" " + match[2] if match[2] else "")

    return re.sub(
        r"(?<![\d-])(\d{4}-\d{2}-\d{2})(?:T(\d{2}:\d{2})(?::\d{2})?(?:[+-]\d{2}:?\d{2}|Z)?)?(?![\d:-])",
        replace,
        text or "",
    )


def day_label(day, *, full=False, reference=None):
    label = day_text(day, full=full, reference=reference)
    attribute = "data-ui-full-date" if full else "data-ui-date"
    locale = f' lang="{current()}"' if full else ""
    year = " data-ui-year" if reference and day[:4] != reference[:4] else ""
    return f'<span{locale} {attribute}="{day}"{year}>{label}</span>'


def agenda_day(day, reference=None):
    try:
        value = Date.fromisoformat(day)
        if value.isoformat() != day:
            raise ValueError
    except ValueError:
        return html.escape(day)
    relative = (
        {0: "Today", 1: "Tomorrow"}.get((value - Date.fromisoformat(reference)).days)
        if reference
        else None
    )
    # Today and Tomorrow show no date beside them: the page already says which day it is. Screen readers still hear it.
    full = day_label(day, full=True, reference=reference)
    return (
        ui(relative) + '<span class="visually-hidden">, ' + full + "</span>"
        if relative
        else full
    )


class InterfaceHTML(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=False)
        self.parts = []
        self.stack = []

    def handle_starttag(self, tag, attrs):
        values = dict(attrs)
        blocked = (
            (self.stack[-1][1] if self.stack else False)
            or "data-content" in values
            or tag in ("script", "style", "pre", "code")
        )
        raw = self.get_starttag_text()
        if not blocked:
            for key in ("aria-label", "title", "placeholder", "alt"):
                value = values.get(key)
                if value and (
                    value in CATALOG
                    or any(pattern.fullmatch(value) for _, pattern in PATTERNS)
                ):
                    raw = re.sub(
                        r"\b" + key + r'=("[^"]*"|\x27[^\x27]*\x27)',
                        key + '="' + html.escape(text(value), quote=True) + '"',
                        raw,
                        count=1,
                    )
                    if "data-ui-" + key not in values:
                        raw = (
                            raw[:-1]
                            + " data-ui-"
                            + key
                            + '="'
                            + html.escape(value, quote=True)
                            + '">'
                        )
        self.parts.append(raw)
        if tag not in (
            "area",
            "base",
            "br",
            "col",
            "embed",
            "hr",
            "img",
            "input",
            "link",
            "meta",
            "param",
            "source",
            "track",
            "wbr",
        ):
            self.stack.append(
                (tag, blocked or "data-ui-text" in values or "data-ui-date" in values)
            )

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)
        if self.stack and self.stack[-1][0] == tag:
            self.stack.pop()

    def handle_endtag(self, tag):
        self.parts.append("</" + tag + ">")
        if self.stack and self.stack[-1][0] == tag:
            self.stack.pop()

    def handle_data(self, data):
        value = data.strip()
        known = value in CATALOG or any(
            pattern.fullmatch(value) for _, pattern in PATTERNS
        )
        if not (self.stack and self.stack[-1][1]) and known:
            # Title is text-only; do not insert markup inside it.
            if self.stack and self.stack[-1][0] == "title":
                if "data-ui-title" not in self.parts[-1]:
                    self.parts[-1] = (
                        self.parts[-1][:-1]
                        + ' data-ui-title="'
                        + html.escape(value, quote=True)
                        + '">'
                    )
                output = html.escape(text(value))
            else:
                output = ui(value)
            self.parts.append(
                data[: len(data) - len(data.lstrip())]
                + output
                + data[len(data.rstrip()) :]
            )
        else:
            self.parts.append(data)

    def handle_entityref(self, name):
        self.parts.append("&" + name + ";")

    def handle_charref(self, name):
        self.parts.append("&#" + name + ";")

    def handle_decl(self, decl):
        self.parts.append("<!" + decl + ">")

    def handle_comment(self, data):
        self.parts.append("<!--" + data + "-->")


GEAR = (
    '<svg class="menu-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" aria-hidden="true" focusable="false">'
    '<path d="M9.3 5.3 10.1 2.7h3.8l.8 2.6 2.5-1.3 2.7 2.7-1.3 2.5 2.6.8v3.8l-2.6.8 1.3 2.5-2.7 2.7-2.5-1.3-.8 2.6h-3.8l-.8-2.6-2.5 1.3-2.7-2.7 1.3-2.5-2.6-.8v-3.8l2.6-.8-1.3-2.5 2.7-2.7Z"/>'
    '<circle cx="12" cy="12" r="3"/></svg>'
)
PALETTE = (
    '<svg class="menu-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" aria-hidden="true" focusable="false">'
    '<path d="M12 3.5a8.5 8.5 0 1 0 0 17c1.4 0 1.9-.9 1.6-2-.4-1.3.4-2.5 1.8-2.5h2.2c1.6 0 2.9-1.3 2.9-3 0-5.2-3.8-9.5-8.5-9.5Z"/>'
    '<circle cx="7.8" cy="11" r="1.1"/><circle cx="10.5" cy="7.4" r="1.1"/><circle cx="15" cy="7.6" r="1.1"/></svg>'
)
BELL = (
    '<svg class="menu-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" aria-hidden="true" focusable="false">'
    '<path d="M6.2 16.5V11a5.8 5.8 0 0 1 11.6 0v5.5l1.7 2H4.5Z"/><path d="M10 20.6a2.1 2.1 0 0 0 4 0"/></svg>'
)
PHONE = (
    '<svg class="menu-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" aria-hidden="true" focusable="false">'
    '<rect x="7" y="2.8" width="10" height="18.4" rx="2.2"/><path d="M10.8 18.2h2.4"/></svg>'
)
PERSON = (
    '<svg class="menu-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" aria-hidden="true" focusable="false">'
    '<circle cx="12" cy="8" r="3.6"/><path d="M4.8 20.2c.9-3.9 3.7-6 7.2-6s6.3 2.1 7.2 6Z"/></svg>'
)
UPDATE_TOGGLE = (
    '<button id="site-update-toggle" type="button" data-state="current" aria-haspopup="dialog" aria-controls="site-patch-note"'
    ' aria-label="What’s new: view patch notes" title="What’s new: view patch notes">'
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true">'
    '<path class="update-arrow" d="M12 19V5m-6 6 6-6 6 6"/>'
    '<path class="update-check" d="M12 4c.6 4.2 2.8 6.4 7 7-4.2.6-6.4 2.8-7 7-.6-4.2-2.8-6.4-7-7 4.2-.6 6.4-2.8 7-7Z"/></svg><span>What’s new</span></button>'
)


def page(source, csrf, return_to="/", avatars=False):
    from .release import VERSION

    # Load the shared response reader before every deferred page script.
    if "/network.js" not in source:
        source = re.sub(
            r"(<head\b[^>]*>)",
            r'\1<script src="/network.js" defer></script>',
            source,
            count=1,
        )
    # Not deferred: it runs right after the page bar, before the page first paints.
    if "/page-bar.js" not in source:
        source = re.sub(
            r'<nav class="edition-switch".*?</nav>',
            lambda match: match[0] + '<script src="/page-bar.js"></script>',
            source,
            count=1,
            flags=re.DOTALL,
        )
    if 'id="site-release"' not in source:
        source = source.replace(
            "</head>",
            '<link rel="stylesheet" href="/update.css"><script src="/update.js" defer></script></head>',
        )
        notice = '<div id="site-release" hidden data-version="' + VERSION + '"></div>'
        source = source.replace("</body>", notice + "</body>")
    else:
        # A proxied backend may have embedded its own fingerprint; the served
        # document must match this process's /api/release source of truth.
        source = re.sub(
            r'id="site-release"[^>]*data-version="[a-f0-9]{64}"',
            'id="site-release" hidden data-version="' + VERSION + '"',
            source,
            count=1,
        )
        if "/update.js" not in source:
            source = source.replace(
                "</head>",
                '<link rel="stylesheet" href="/update.css"><script src="/update.js" defer></script></head>',
            )
    config = html.escape(json.dumps({"language": current(), "csrf": csrf}), quote=True)
    # Top-right utility cluster: the menus (four signed in, one Settings otherwise) plus the
    # update pill's fixed slot. Native details/summary keeps every control usable without
    # JavaScript; each panel is an absolutely positioned dropdown.
    account = ""
    match = re.search(r'<nav class="account-tools".*?</nav>', source, flags=re.DOTALL)
    if match:
        account = match[0]
        source = source[: match.start()] + source[match.end() :]
    close = (
        '<button class="settings-close" type="button" aria-label="Close menu"><svg viewBox="0 0 20 20" width="16" height="16" fill="none" aria-hidden="true">'
        '<path d="m6 6 8 8m0-8-8 8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg></button>'
    )
    language_form = (
        '<form id="language-form" class="language-toolbar" action="/api/language" method="post">'
        '<label for="website-language">Website language</label><select id="website-language" name="language">'
        + "".join(
            f'<option value="{code}" lang="{code}"'
            + (" selected" if code == current() else "")
            + " data-content>"
            + label
            + "</option>"
            for code, label in (("en", "English"), ("zh-CN", "简体中文"))
        )
        + '</select><input type="hidden" name="csrf" value="'
        + html.escape(csrf or "", quote=True)
        + '">'
        '<input type="hidden" name="return_to" value="'
        + html.escape(return_to, quote=True)
        + '">'
        '<noscript><button type="submit">Apply</button></noscript><span id="language-feedback" role="status"></span></form>'
    )
    appearance = '<form id="color-scheme-form"></form>'  # Filled by color_schemes.page.
    # The linked app reveals this for its own widgets; see app.js.
    widgets = (
        '<form id="widget-theme-form" class="language-toolbar" hidden>'
        '<label for="widget-theme">Widget theme</label><select id="widget-theme" name="theme">'
        + "".join(
            f'<option value="{code}">{label}</option>'
            for code, label in (
                ("clock", "Day and night by the clock"),
                ("phone", "Follow the phone’s dark mode"),
                ("day", "Always the day scheme"),
                ("night", "Always the night scheme"),
            )
        )
        + '</select><p class="notification-note">For this phone’s home screen widgets. The clock switches at 06:00 and 18:00, like the website.</p>'
        '<span id="widget-theme-feedback" role="status"></span></form>'
    )
    # Hosted pages reveal this where the device can show notifications; see app.js.
    notifications = (
        '<form id="notification-form" class="language-toolbar notification-settings" hidden>'
        '<h3 class="color-scheme-heading notification-heading">Notifications</h3><p id="notification-status"></p>'
        '<button type="button" id="notification-device" hidden></button>'
        '<fieldset id="notification-choices" hidden><fieldset id="notification-kinds"><legend>Notify me when</legend>'
        + "".join(
            f'<label><input type="checkbox" name="{name}"> {label}</label>'
            for name, label in (
                ("briefing", "A briefing is ready"),
                ("waiting", "My secretary needs my answer"),
                ("chat", "A chat reply is finished"),
                ("events", "An event is about to start"),
            )
        )
        + '</fieldset><label for="notification-lead">Remind me before events</label><select id="notification-lead" name="lead">'
        + "".join(
            f'<option value="{minutes}">{minutes} minutes</option>'
            for minutes in (5, 10, 15, 30, 60)
        )
        + '</select><fieldset id="briefing-reminders"><legend>Remind me to prepare a briefing</legend>'
        + "".join(
            f'<div class="briefing-reminder"><label><input type="checkbox" name="{kind}"> {label}</label>'
            f'<input type="time" name="{kind}_time" aria-label="{label} reminder time" required></div>'
            for kind, label in (("gm", "Morning briefing"), ("gn", "Evening briefing"))
        )
        + '<p class="notification-note">Sent at that time only if the briefing isn’t prepared yet.</p></fieldset></fieldset>'
        '<span id="notification-feedback" role="status"></span></form>'
    )
    phones = (
        '<form id="app-link-form" class="language-toolbar app-link-settings" hidden>'
        '<h3 class="color-scheme-heading app-link-heading">Linked phones</h3>'
        '<label for="app-link-code">Code from the app</label>'
        '<input id="app-link-code" name="code" autocomplete="off" autocapitalize="characters" spellcheck="false" inputmode="text" placeholder="ABCD-2345" required>'
        '<button type="submit">Link phone</button><ul id="app-links"></ul>'
        '<span id="app-link-feedback" role="status"></span></form>'
    )
    devices = (
        '<section id="notification-devices" class="language-toolbar notification-settings" hidden>'
        '<h3 class="color-scheme-heading notification-heading">Devices with notifications</h3>'
        '<p class="notification-note">Turn off notifications on a device you no longer use.</p>'
        '<ul id="notification-device-list"></ul><span id="notification-devices-feedback" role="status"></span></section>'
    )
    # location.js reveals this once /api/location confirms an initialized profile.
    location_form = (
        (
            '<form id="location-form" class="language-toolbar" hidden>'
            '<label for="account-location">Location</label>'
            '<p id="location-current" class="location-current"></p>'
            '<div class="location-search-row">'
            '<input id="account-location" name="location" type="search" autocomplete="off" placeholder="Search city, e.g. London or Tokyo">'
            '<button id="location-search" type="submit">Search</button>'
            "</div>"
            '<ul id="location-results" class="location-results" role="listbox" aria-label="Matching locations" hidden></ul>'
            '<p class="notification-note">Updates weather, air quality, and time zone across your account.</p>'
            '<span id="location-feedback" role="status"></span></form>'
        )
        if avatars or account
        else ""
    )
    # avatar.js fills in the choices and reveals the picker once the account's avatars load.
    avatar = (
        (
            '<section id="avatar-settings" class="language-toolbar" aria-labelledby="avatar-settings-heading" hidden>'
            '<h3 id="avatar-settings-heading" class="color-scheme-heading">Secretary avatar</h3>'
            '<div class="avatar-previews" role="listbox" aria-label="Secretary avatars"></div>'
            '<p class="avatar-upload-heading">Upload your own avatar</p><div class="avatar-uploads">'
            + "".join(
                f'<button type="button" class="avatar-upload" data-avatar-upload="{kind}" aria-label="{label}">{text}</button>'
                for kind, text, label in (
                    ("day", "Scene · day", "Upload day scene"),
                    ("night", "Scene · night", "Upload night scene"),
                    ("profile", "Profile", "Upload profile picture"),
                )
            )
            + '</div><input type="file" data-avatar-file accept="image/png,image/jpeg,image/webp" aria-label="Upload your own avatar" hidden>'
            '<p class="notification-note">PNG, JPEG or WebP, up to 5 MB. Missing images are filled in from the ones you upload.</p>'
            '<span class="avatar-feedback" role="status"></span></section>'
        )
        if avatars or account
        else ""
    )

    def menu(key, icon, title, subtitle, body):
        return (
            f'<details class="menu" id="{key}-menu"><summary title="{title}">'
            + icon
            + f'<span class="menu-label">{title}</span></summary>'
            '<div class="menu-panel"><div class="settings-menu-header">'
            + icon
            + f"<div><h2>{title}</h2>"
            + (f"<p>{subtitle}</p>" if subtitle else "")
            + "</div>"
            + close
            + "</div>"
            + body
            + "</div></details>"
        )

    # Signed in, each job has its own short pop-up: Appearance and Notifications belong to this
    # device; Phones and Account follow the owner everywhere. Without an account (sign-in page,
    # local viewer) one Settings pop-up holds language, appearance and avatar for this device.
    if account:
        menus = (
            menu(
                "prefs", PALETTE, "Appearance", "This device only", appearance + widgets
            )
            + menu("notify", BELL, "Notifications", "", notifications + devices)
            + menu("phones", PHONE, "Phones", "", phones)
            + menu(
                "account",
                PERSON,
                "Account",
                "On every device you sign in on",
                language_form + location_form + avatar + account,
            )
        )
    else:
        menus = menu(
            "prefs",
            GEAR,
            "Settings",
            "",
            language_form + location_form + appearance + avatar,
        )
    # The update pill is in the page from the start, so the top row doesn't shift when update.js finds the notes.
    controls = (
        '<div class="toolbar-row">'
        + menus
        + '<span id="update-slot">'
        + UPDATE_TOGGLE
        + "</span></div>"
    )
    if avatar and "/avatar.js" not in source:
        source = source.replace(
            "</head>",
            '<link rel="stylesheet" href="/avatar.css"><script src="/avatar.js" defer></script></head>',
            1,
        )
    if location_form and "/location.js" not in source:
        source = source.replace(
            "</head>",
            '<script src="/location.js" defer></script></head>',
            1,
        )
    if 'id="language-form"' not in source:
        source = re.sub(
            r"(<body\b[^>]*>)", lambda match: match[0] + controls, source, count=1
        )
    elif account and 'id="account-menu"' not in source:
        # A proxied backend page brings device-only menus; signed in, they are rebuilt with Account.
        source = re.sub(
            r'<div class="toolbar-row">.*?<span id="update-slot">.*?</button></span></div>',
            lambda _: controls,
            source,
            count=1,
            flags=re.DOTALL,
        )
    marker = '<div id="language-config" hidden data-config="' + config + '"></div>'
    if 'id="language-config"' in source:
        source = re.sub(
            r'<div id="language-config"[^>]*></div>', lambda _: marker, source, count=1
        )
        source = re.sub(
            r'(<input type="hidden" name="csrf" value=")[^"]*(")',
            lambda match: match[1] + html.escape(csrf or "", quote=True) + match[2],
            source,
        )
        source = re.sub(
            r'(<input type="hidden" name="return_to" value=")[^"]*(")',
            lambda match: match[1] + html.escape(return_to, quote=True) + match[2],
            source,
        )
    else:
        source = source.replace(
            "</head>", '<script src="/language.js" defer></script></head>'
        )
        source = source.replace("</body>", marker + "</body>")
    return translate(color_schemes.page(source, csrf, return_to))


def translate(source):
    """Interface text in the current language; saved content (data-content) stays as written."""
    source = re.sub(
        r'<html\b[^>]*\blang="[^"]*"',
        lambda match: re.sub(r'lang="[^"]*"', 'lang="' + current() + '"', match[0]),
        source,
        count=1,
    )
    parser = InterfaceHTML()
    parser.feed(source)
    parser.close()
    return "".join(parser.parts)
