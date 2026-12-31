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


def page(source, csrf, return_to="/"):
    """Inject language + appearance toolbar into auth and outage HTML pages."""
    # Load the shared response reader before every deferred page script.
    if "/network.js" not in source:
        source = re.sub(
            r"(<head\b[^>]*>)",
            r'\1<script src="/network.js" defer></script>',
            source,
            count=1,
        )
    config = html.escape(json.dumps({"language": current(), "csrf": csrf}), quote=True)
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
    menu = (
        '<details class="menu" id="prefs-menu"><summary title="Settings">'
        + GEAR
        + '<span class="menu-label">Settings</span></summary>'
        '<div class="menu-panel"><div class="settings-menu-header">'
        + GEAR
        + "<div><h2>Settings</h2></div>"
        + close
        + "</div>"
        + language_form
        + appearance
        + account
        + "</div></details>"
    )
    controls = '<div class="toolbar-row">' + menu + "</div>"
    if 'id="language-form"' not in source:
        source = re.sub(
            r"(<body\b[^>]*>)", lambda match: match[0] + controls, source, count=1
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
