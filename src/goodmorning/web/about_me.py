"""About me: pure-data helpers and field persistence for what the secretary knows about the user.

Simple text fields and the evening extras' switches save through `set_profile_fields`;
anything that needs a provider or feed check stays in chat.
"""

import sqlite3
from collections import Counter

from goodmorning import anime, games, stocks
from goodmorning.calendar import public_holidays
from goodmorning.records import celebrations
from goodmorning.records import memory as memories
from goodmorning.records.inbox_store import InboxStore
from goodmorning.runtime_files import PROFILE_TEXT_MAX as LONG
from goodmorning.runtime_files import SECRETARY_NAME_MAX as SHORT
from goodmorning.runtime_files import (
    normalize_secretary_name,
    profile_fields,
    set_profile_fields,
)
from goodmorning.setup_flow import GENDERS

# Edited on the page: key -> label, character limit.
TEXT = {
    "secretary_name": ("Your secretary’s name", SHORT),
    "user_name": ("What {name} calls you", SHORT),
    "work_days": ("Work days", LONG),
    "work_hours": ("Work hours", LONG),
    "sleep_time": ("Bedtime", LONG),
    "secretary_tone": ("Tone", LONG),
    "special_needs": ("Things to keep in mind", LONG),
    "occupations": ("Roles", LONG),
    "expertise_fields": ("Expertise", LONG),
    "industry": ("Industry", LONG),
    "project_scope": ("Project areas", LONG),
    "knowledge_area": ("Knowledge area", LONG),
}
# Lines that name the secretary, and how each reads before a name is saved.
UNNAMED = {
    "{name}’s notes about you": "Your secretary’s notes about you",
    "What {name} calls you": "What your secretary calls you",
    "How {name} talks with you": "How your secretary talks with you",
    "{name} doesn’t know yet": "Your secretary doesn’t know yet",
    "Ask {name}": "Ask your secretary",
    "What {name} has learned from your chats, check-ins and plans.": "What your secretary has learned from your chats, check-ins and plans.",
    "Tell {name} about it, or save a to-do for it. Rename or finish a project the same way.": "Tell your secretary about it, or save a to-do for it. Rename or finish a project the same way.",
}
SOURCES = {"anilist": "AniList", "bangumi": "Bangumi", "myanimelist": "MyAnimeList"}
SHOWN_HOLDINGS = 5
PARTS = {"life": "Your life", "likes": "How you like things", "lately": "Lately"}
# The user-facing reason for each rule `set_profile_fields` enforces.
REASONS = {
    "use 1-30 characters": "Use up to 30 characters.",
    "use at most 300 characters": "Use up to 300 characters.",
    "no control characters or newlines": "Keep it on one line.",
    "include at least one letter or number": "Include at least one letter or number.",
}


class Invalid(ValueError):
    """A value the user can fix; the message is interface text."""


def saved_name(fields, key="secretary_name"):
    try:
        return normalize_secretary_name(fields.get(key, ""), key)
    except ValueError:
        return ""


def portrait(app):
    """The secretary's chosen picture, as on the weekly letters."""
    avatar = app.avatar_sources().get(app.avatar()) or {}
    return avatar.get("profile") or avatar.get("day") or ""


def extras_state(runtime, fields):
    """Which evening extras are configured and can be switched on."""
    configured = {"weekly_letter": True}
    try:
        chosen = anime.settings(runtime)
        if chosen["account"] or chosen["titles"]:
            configured["anime_updates"] = True
    except anime.AnimeError:
        pass
    try:
        chosen = games.settings(runtime)
        if chosen["account"] or chosen["titles"]:
            configured["game_sales"] = True
    except games.GameError:
        pass
    try:
        stocks.holdings(fields.get("stock_holdings", ""))
        configured["stock_report"] = True
    except stocks.StockError:
        pass
    return configured


def holiday_regions():
    """Every region the picker offers, with its country and region names in both website languages."""
    return [
        {
            "code": code,
            "country": [
                region["country"],
                public_holidays.named(region["country"], "zh-CN"),
            ],
            **(
                {}
                if region["label"] == region["country"]
                else {
                    "region": [
                        region["label"],
                        public_holidays.named(region["label"], "zh-CN"),
                    ]
                }
            ),
        }
        for code, region in public_holidays.REGIONS.items()
    ]


def open_todos(runtime):
    """Open to-dos per project, matched the way memory matches project names."""
    try:
        inbox = InboxStore(runtime)
    except (sqlite3.Error, ValueError):
        return Counter()  # No to-dos saved yet.
    try:
        if inbox.version != 2:
            return Counter()
        return Counter(
            memories.key(label)
            for (label,) in inbox.db.execute(
                "SELECT json_extract(data,'$.project') FROM tasks WHERE json_extract(data,'$.status') IN ('open','partial','blocked') "
                "AND COALESCE(json_extract(data,'$.kind'),'')=''"
            )
            if label
        )
    finally:
        inbox.close()


def remember(app, key, text, revision):
    """Switch memory on or off, forget one project, or rewrite one part or project entry.

    `revision` is the note the page showed, so an edit open while the secretary changed the note never overwrites it."""
    data = memories.load(app.runtime)
    try:
        if revision != data["revision"]:
            raise ValueError(
                "revision_conflict"
            )  # First, so a project renamed or forgotten meanwhile says so too.
        if key == "memory":
            if text not in ("true", "false"):
                raise ValueError("Invalid switch")
            saved = memories.change(app.runtime, revision, enabled=text == "true")
        elif key == "forget":
            if text.startswith("project:") and memories.find(
                data["projects"], text.removeprefix("project:")
            ):
                saved = memories.change(
                    app.runtime,
                    revision,
                    note={"projects": {text.removeprefix("project:"): None}},
                )
            else:
                raise ValueError("Invalid change")
        elif key.removeprefix("memory:") in memories.PARTS:
            saved = memories.change(
                app.runtime, revision, note={key.removeprefix("memory:"): text}
            )
            text = memories.load(app.runtime)["note"][key.removeprefix("memory:")]
        elif key.startswith("project:") and memories.find(
            data["projects"], key.removeprefix("project:")
        ):
            # Only an existing entry: projects start in chat or with their first to-do.
            saved = memories.change(
                app.runtime,
                revision,
                note={"projects": {key.removeprefix("project:"): text}},
            )
            text = memories.find(
                memories.load(app.runtime)["projects"], key.removeprefix("project:")
            )["note"]
        else:
            raise ValueError("This can only be changed in chat")
    except ValueError as error:
        reason = {
            "memory_off": "Turn memory on to edit it.",
            "revision_conflict": "Your secretary just changed this. Refresh the page to see the latest.",
            "memory_too_long": f"The whole note fits {memories.LENGTH:,} characters. Shorten it a little.",
            "project_too_long": f"A project fits {memories.PROJECT} characters. Shorten it a little.",
            "invalid_input": "Use plain text.",
        }.get(str(error).split(":", 1)[0])
        if reason:
            raise Invalid(reason) from None
        raise
    return {"field": key, "value": text, "revision": saved["revision"]}


def save(app, body):
    """One field per request: a text field's new value, or an evening extra switched on or off."""
    if (
        not isinstance(body, dict)
        or set(body) - {"revision"} != {"field", "value"}
        or not isinstance(body["field"], str)
        or not isinstance(body["value"], str)
    ):
        raise ValueError("Invalid About me change")
    key, text = body["field"], body["value"]
    if not (app.runtime / "profile.md").is_file():
        raise ValueError("No profile to change yet")
    if key in ("memory", "forget") or key.startswith(("memory:", "project:")):
        revision = body.get("revision", memories.load(app.runtime)["revision"])
        if type(revision) is not int:
            raise ValueError("Invalid About me change")
        return remember(app, key, text, revision)
    if key in ("anime_updates", "game_sales", "stock_report", "weekly_letter"):
        if text not in ("true", "false"):
            raise ValueError("Invalid switch")
        if text == "true" and key not in extras_state(
            app.runtime, profile_fields(app.runtime)
        ):
            raise Invalid("Ask your secretary to set this up first.")
    elif key == "birthday":
        try:
            text = celebrations.birthday(text)
        except ValueError:
            raise Invalid("Pick a real month and day.") from None
    elif key == "gender":
        if text not in GENDERS:
            raise ValueError("Invalid gender")
    elif key == "holiday_countries":
        text = (
            ", ".join(public_holidays.regions(text)) or "none"
        )  # Nothing chosen saves "none", as declining in chat does.
    elif key not in TEXT:
        raise ValueError("This can only be changed in chat")
    try:
        saved = set_profile_fields(app.runtime, {key: text})[key]
    except ValueError as error:
        reason = next(
            (message for rule, message in REASONS.items() if rule in str(error)), None
        )
        if reason:
            raise Invalid(reason) from None
        raise
    return {"field": key, "value": saved}
