"""Account-local, durable conversations for website setup and secretary chats."""

import datetime as dt
import hashlib
import html
import json
import logging
import re
import secrets
import threading
import time
from urllib.error import HTTPError
from urllib.parse import urlencode
from zoneinfo import ZoneInfo

from goodmorning import setup_flow, setup_guides
from goodmorning.runtime_files import atomic_text

from . import language as ui
from . import models as site_models
from .about_me import desk_link
from .avatar_images import image_urls
from .briefing_resources import favicon_links
from .chat_uploads import MAX_UPLOAD_BYTES, Uploads, attachment_ids
from .session_inventory import chat_session_title

MODES = {
    "initialize": "Initialize",
    "secretary": "Secretary",
    "todo": "To-do",
    "eureka": "Eureka",
}
# Secretary now saves to-dos and ideas itself; older To-do/Eureka chats stay readable and replyable.
NEW_MODES = ("initialize", "secretary")
OUTREACH_TITLE = "A note from your secretary"
# An engine stores an accepted prompt at once; wait this long before calling an unseen one not sent.
DELIVERY_GRACE = 120

AVATARS = (
    ("f1", "desk-secretary.png", "Classic"),
    ("f2", "desk-secretary-f2.png", "Female 2"),
    ("m1", "desk-secretary-m1.png", "Male 1"),
    ("m2", "desk-secretary-m2.png", "Male 2"),
)
AVATAR_IDS = tuple(entry[0] for entry in AVATARS)
# Each built-in avatar has a lamp-lit night scene, a daylight scene, a gently animated copy of each scene
# and a round profile picture.
AVATAR_FILES = {
    entry: {
        "night": filename,
        "day": filename.replace(".png", "-day.png"),
        "nightAnimated": filename.replace(".png", "-animated.png"),
        "dayAnimated": filename.replace(".png", "-day-animated.png"),
        "profile": filename.replace(".png", "-profile.png"),
    }
    for entry, filename, _ in AVATARS
}


def avatar_variant(theme):
    return "night" if theme == "gn" else "day"


def avatar_widget(selected="f1", sources=None, class_name="desk-figure", theme="gm"):
    custom = (sources or {}).get("custom")
    sources = {
        entry: (sources or {}).get(entry)
        or {variant: "/" + name for variant, name in files.items()}
        for entry, files in AVATAR_FILES.items()
    }
    if custom:
        sources["custom"] = custom
    ids = tuple(sources)
    selected = selected if selected in ids else "f1"
    variant = avatar_variant(theme)
    options = html.escape(
        json.dumps([{"id": entry, **sources[entry]} for entry in ids]), quote=True
    )
    profile = sources[selected]["profile"] or ""
    animated = sources[selected].get(variant + "Animated")
    # Display only: the avatar is chosen in the Account menu (language.py).
    return (
        f'<figure class="{class_name} avatar-display" data-avatar="{selected}" data-profile="{html.escape(profile, quote=True)}" data-avatar-options="{options}">'
        '<div class="avatar-frame">'
        # Only the main portrait moves, and never for readers who ask for reduced motion.
        "<picture>"
        + (
            f'<source media="(prefers-reduced-motion: no-preference)" srcset="{html.escape(animated, quote=True)}">'
            if animated
            else ""
        )
        + f'<img class="avatar-image" src="{html.escape(sources[selected][variant], quote=True)}" alt="Secretary avatar" width="220" height="220"></picture>'
        f'<img class="avatar-profile" src="{html.escape(profile or sources[selected][variant], quote=True)}" alt="" width="44" height="44">'
        "</div></figure>"
    )


def avatar_id(value):
    if value not in (*AVATAR_IDS, "custom"):
        raise ValueError("Unknown secretary avatar")
    return value


def read_avatar(runtime):
    from pathlib import Path

    path = Path(runtime) / "website-avatar.json"
    if path.is_symlink():
        raise ValueError("Unsafe avatar storage")
    try:
        raw = path.read_text(encoding="utf-8")
    except FileNotFoundError:
        return "f1"
    except OSError:
        return "f1"
    try:
        selected = avatar_id(json.loads(raw).get("avatar"))
        return "f1" if selected == "custom" and not image_urls(runtime) else selected
    except (ValueError, AttributeError, TypeError):
        return "f1"


def write_avatar(runtime, value):
    from pathlib import Path

    avatar_id(value)
    if value == "custom" and not image_urls(runtime):
        raise ValueError("Upload a secretary avatar first")
    path = Path(runtime) / "website-avatar.json"
    if path.is_symlink():
        raise ValueError("Unsafe avatar storage")
    atomic_text(path, json.dumps({"avatar": value}) + "\n")
    return value


def active(item):
    """When the user last wrote in a conversation; its opening turn carries the conversation's own time."""
    return max(
        [item.get("created") or 0]
        + [turn.get("created") or 0 for turn in item.get("turns", [])]
        + [item.get("dropped", {}).get("created") or 0]
    )


def identifier(value):
    if not isinstance(value, str) or not re.fullmatch("[a-f0-9]{32}", value):
        raise ValueError("Invalid conversation request")
    return value


MESSAGE_CHARS = 8000
DROPPED_FILES = 100
DROPPED_NAME_CHARS = 240
# The largest valid dropped-message notice: JSON writes a character in at most 6 bytes, and each
# file's ID, size and keys fit in 128.
DROPPED_BODY_BYTES = (
    6 * (MESSAGE_CHARS + DROPPED_FILES * DROPPED_NAME_CHARS)
    + DROPPED_FILES * 128
    + 1024
)


def arrival(entry):
    """When a message reached the gateway, which a queue may have held it at long before its backend."""
    return entry.get("arrived") or entry.get("created") or 0


def message(value):
    if not isinstance(value, str) or len(value) > MESSAGE_CHARS or "\x00" in value:
        raise ValueError("Use a message of up to 8,000 characters")
    if re.match(r"^\s*/[a-zA-Z]", value):
        raise ValueError("Write in your own words; no commands are needed")
    return value.strip()


def question_text(form, language):
    parts = [form.get("title") or ui.text("A question for you", lang=language)]
    for field in form["fields"]:
        if field.get("hidden"):
            continue
        parts.append(field.get("title") or ui.text("Your answer", lang=language))
        if field.get("description"):
            parts.append(field["description"])
        for option in field.get("options", []):
            parts.append(
                "• "
                + option["label"]
                + (": " + option["description"] if option.get("description") else "")
            )
    return "\n".join(parts)


def answer_text(form, answer, language):
    parts = []
    for field in form["fields"]:
        if field["key"] not in answer:
            continue
        value = answer[field["key"]]
        options = {
            option["value"]: option["label"] for option in field.get("options", [])
        }
        values = value if isinstance(value, list) else [value]
        labels = [
            ui.text("Yes" if entry else "No", lang=language)
            if isinstance(entry, bool)
            else str(options.get(entry, entry))
            for entry in values
        ]
        parts.append(
            (field.get("title") or ui.text("Your answer", lang=language))
            + ": "
            + (", ".join(labels) or "—")
        )
    return "\n".join(parts) or "—"


def page_mark(body):
    """The sending page's own token, kept only as a hash: website settings go to that page alone.
    The gateway hashes it before queueing or forwarding (`page_hash`); the local viewer sends `page`."""
    token, digest = body.get("page"), body.get("page_hash")
    if token is None and digest is None:
        return {}
    if (
        token is not None
        and digest is None
        and isinstance(token, str)
        and re.fullmatch("[a-f0-9]{32}", token)
    ):
        return {"page": hashlib.sha256(token.encode()).hexdigest()}
    if (
        token is None
        and isinstance(digest, str)
        and re.fullmatch("[a-f0-9]{64}", digest)
    ):
        return {"page": digest}
    raise ValueError("Invalid page")


def widget_targets(body):
    """The account's devices and phones the gateway lists with a widget message, each a name and the
    gateway's reference to that one device, so the secretary names exactly one of them and the request
    keeps which; only the gateway sends them, with the widget's source."""
    if "targets" not in body:
        return {}
    targets = body["targets"]
    if (
        body.get("source") != "widget"
        or not isinstance(targets, dict)
        or set(targets) != {"devices", "phones"}
        or any(
            not isinstance(entries, list)
            or len(entries) > 40
            or any(
                not isinstance(entry, dict)
                or set(entry) != {"name", "ref"}
                or not isinstance(entry["name"], str)
                or not re.fullmatch(r"[^\x00-\x1f\x7f]{1,80}", entry["name"])
                or not isinstance(entry["ref"], str)
                or not re.fullmatch(r"[0-9a-f]{24}", entry["ref"])
                for entry in entries
            )
            for entries in targets.values()
        )
    ):
        raise ValueError("Invalid targets")
    return {"targets": targets}


def hash_page(body):
    """The gateway's copy of a message or answer, with the page token replaced by its hash."""
    mark = page_mark(body)
    body = {key: value for key, value in body.items() if key != "page"}
    return body | ({"page_hash": mark["page"]} if mark else {})


def answer_turn(chat, request):
    """The stable turn of an answer, known before it is sent, so a queued or retried answer keeps it."""
    return hashlib.sha256(("answer:" + chat + ":" + request).encode()).hexdigest()[:32]


def model_answer(form, answer):
    """The engine's own wording for a question tool result, so a later answer reads as one."""
    parts = []
    for field in form["fields"]:
        value = answer.get(field["key"])
        values = [] if value is None else value if isinstance(value, list) else [value]
        text = ", ".join(
            ("Yes" if entry else "No") if isinstance(entry, bool) else str(entry)
            for entry in values
        )
        parts.append(
            json.dumps(
                field.get("description") or field.get("title") or field["key"],
                ensure_ascii=False,
            )
            + "="
            + json.dumps(text or "Unanswered", ensure_ascii=False)
        )
    return (
        "User has answered your questions: "
        + ", ".join(parts)
        + ". You can now continue with the user's answers in mind."
    )


def valid_answer(form, answer):
    fields = {field["key"] for field in form["fields"]}
    if (
        not isinstance(answer, dict)
        or not answer
        or set(answer) - fields
        or any(
            not isinstance(value, (str, bool, int, float))
            and not (
                isinstance(value, list)
                and all(isinstance(entry, str) for entry in value)
            )
            for value in answer.values()
        )
        or len(json.dumps(answer, ensure_ascii=False)) > 8000
    ):
        raise ValueError("Invalid answer")
    return answer


def parked_forms(questions):
    """Saved questions still waiting for the user."""
    return [
        entry["form"]
        for entry in questions
        if entry.get("parked") and "answer" not in entry and "skipped" not in entry
    ]


def close_question(chamber, session, form):
    """Closes an engine question whose copy is already saved. Returns False only when someone answered it
    in the engine first, and None when it is still open; the next read retries."""
    try:
        chamber.request(f"/api/session/{session}/form/{form}", method="DELETE")
        return True
    except HTTPError:
        try:
            state = chamber.request(f"/api/session/{session}/form/{form}")["data"][
                "state"
            ]["status"]
        except HTTPError as error:
            return True if error.code == 404 else None
        except Exception:
            return None
        return None if state == "pending" else state != "answered"
    except Exception:
        return None


def question_tool(entry):
    return entry["form"].get("metadata", {}).get("tool", {}).get("id")


def expired_questions(messages, questions, language):
    """Fill in questions the engine closed. A saved question appears where it was asked once it is
    answered or skipped; while it waits, only its form shows. An older unsaved question shows as expired:
    the form when this page saw it, otherwise a plain note. Also returns the saved questions shown here."""
    saved = {question_tool(entry): entry for entry in questions}
    result, shown = [], set()
    for entry in messages:
        tools = entry.pop("_tools", None)
        if tools is None:
            result.append(entry)
            continue
        known = [saved[tool] for tool in tools if tool in saved]
        parked = [question for question in known if question.get("parked")]
        if parked:
            shown.update(question["id"] for question in parked)
            result.extend(
                {
                    "id": "question:" + question["id"],
                    "role": "assistant",
                    "kind": "question" if "answer" in question else "skipped",
                    "language": question["language"],
                    "text": question_text(question["form"], question["language"]),
                }
                for question in parked
                if "answer" in question or "skipped" in question
            )
            continue
        if any("answer" in question for question in known):
            continue
        shown.update(question["id"] for question in known)
        entry["language"] = known[0]["language"] if known else language
        entry["text"] = "\n\n".join(
            question_text(question["form"], question["language"]) for question in known
        ) or ui.text("Your secretary asked you something here.", lang=entry["language"])
        result.append(entry)
    return result, shown


def question_history(messages, questions, pending, complete):
    """Insert account-local form exchanges at their original transcript positions."""
    anchors = {entry["id"] for entry in messages}
    additions = {}
    for entry in questions:
        language = entry["language"]
        exchanges = []
        if "answer" in entry or entry["id"] not in pending:
            exchanges.append(
                (
                    entry["after"],
                    {
                        "id": "question:" + entry["id"],
                        "role": "assistant",
                        "kind": "question",
                        "language": language,
                        "text": question_text(entry["form"], language),
                    },
                )
            )
        if "answer" in entry:
            exchanges.append(
                (
                    entry["answer_after"],
                    {
                        "id": "answer:" + entry["id"],
                        "role": "user",
                        "kind": "answer",
                        "language": language,
                        "text": answer_text(entry["form"], entry["answer"], language),
                    },
                )
            )
        for anchor, exchange in exchanges:
            # Do not move old exchanges into the newer, bounded transcript window.
            if anchor in anchors or anchor is None and complete:
                additions.setdefault(anchor, []).append(exchange)
    result = list(additions.get(None, []))
    for entry in messages:
        result.append(entry)
        result.extend(additions.get(entry["id"], []))
    return result


def chat_language(item, latest=False):
    """A secretary-opened conversation speaks its opening's language until the user replies."""
    if item["turns"]:
        return item["turns"][-1 if latest else 0].get("language", "en")
    return item.get("opening", {}).get("language", "en" if not latest else None)


def is_setup_start(turn):
    """The Initialize button's own message (or none) asks for nothing beyond setup itself."""
    return not turn["attachments"] and turn["text"] in (
        "",
        ui.text(setup_flow.START, lang=turn.get("language", "en")),
    )


def opening_message(opening):
    return {
        "id": opening["id"],
        "role": "assistant",
        "text": opening["text"],
        "attachments": [],
        "kind": "outreach",
        "language": opening["language"],
    }


class Chats:
    source = None  # "local viewer" on a local install, whose only menu is Settings.

    def __init__(self, runtime, chamber):
        self.runtime, self.chamber = runtime, chamber
        self.uploads = Uploads(runtime)
        self.lock = threading.RLock()
        self.title_cache = {}
        self.title_states = {}
        self.titles_checked = float("-inf")
        self.directory = runtime / "browser-chats"
        self.path = self.directory / "chats.json"
        if self.directory.is_symlink() or self.path.is_symlink():
            raise ValueError("Unsafe conversation storage")
        self.directory.mkdir(mode=0o700, exist_ok=True)
        if self.path.exists() and self.path.stat().st_size > 8_000_000:
            raise ValueError("Conversation registry exceeds its limit")
        self.items = json.loads(self.path.read_text()) if self.path.exists() else {}
        for item in self.items.values():
            if item["state"] == "starting":
                item.update(state="uncertain", uncertain_since=time.time())
        if self.items:
            self.save()

    def save(self):
        if self.directory.is_symlink() or self.path.is_symlink():
            raise ValueError("Unsafe conversation storage")
        raw = json.dumps(self.items, ensure_ascii=False) + "\n"
        if len(raw.encode()) > 8_000_000:
            raise ValueError("Conversation registry exceeds its limit")
        atomic_text(self.path, raw)

    def capacity(self, text):
        # Leave room for dispatch metadata; never grow beyond the restart read limit.
        size = len(json.dumps(self.items, ensure_ascii=False).encode())
        if size + len(json.dumps(text, ensure_ascii=False).encode()) + 1024 > 7_500_000:
            raise ValueError("Conversation storage needs administrator archival")

    def get(self, chat):
        identifier(chat)
        with self.lock:
            if chat not in self.items:
                raise ValueError("Unknown conversation")
            return dict(self.items[chat])

    def attachment_ids(self):
        """Every upload ID a conversation names, so expired uploads keep their tombstones."""
        with self.lock:
            return {
                entry["id"]
                for item in self.items.values()
                for turn in item.get("turns", []) + [item.get("dropped", {})]
                for entry in turn.get("attachments", [])
            }

    def listing(self):
        with self.lock:
            self.title_states = {
                chat: state
                for chat, state in self.title_states.items()
                if chat in self.items
            }
            items = [dict(item) for item in reversed(list(self.items.values()))][:100]
            sessions = {item["session"]: item for item in items if item.get("session")}
            self.title_cache = {
                session: title
                for session, title in self.title_cache.items()
                if session in sessions
            }
            pending = any(
                item.get("native_title") and session not in self.title_cache
                for session, item in sessions.items()
            )
            refresh = (
                self.chamber
                and sessions
                and time.monotonic() - self.titles_checked >= (3 if pending else 30)
            )
            if refresh:
                self.titles_checked = time.monotonic()
        if refresh:
            cursor = None
            missing = set(sessions)
            try:
                for _ in range(5):
                    query = {
                        "limit": 100,
                        **({"cursor": cursor} if cursor else {"order": "desc"}),
                    }
                    page = self.chamber.request("/api/session?" + urlencode(query))
                    for entry in page["data"]:
                        session, title = entry.get("id"), entry.get("title")
                        if session not in sessions:
                            continue
                        missing.discard(session)
                        if not isinstance(title, str) or not title.strip():
                            continue
                        item = sessions[session]
                        language = chat_language(item)
                        label = ui.text(MODES[item["mode"]], lang=language)
                        # A seeded raw-message title is not an AI summary.
                        if (
                            title == chat_session_title(label, item["title"])
                            or title == chat_session_title(label, "")
                            or title == label
                            or re.fullmatch(
                                r"New session - \d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z",
                                title,
                            )
                        ):
                            continue
                        title = " ".join(title.removeprefix("GoodMorning · ").split())[
                            :160
                        ]
                        with self.lock:
                            self.title_cache[session] = title
                    next_cursor = page.get("cursor", {}).get("next")
                    if not missing or not next_cursor or next_cursor == cursor:
                        break
                    cursor = next_cursor
            except Exception:
                pass  # Title lookup must not hide preserved conversations during an outage.
        with self.lock:
            return [self._entry(item) for item in items]

    def _entry(self, item):
        return {
            "id": item["id"],
            "mode": item["mode"],
            "title": (
                (item["title"] or ui.text(OUTREACH_TITLE))
                if "opening" in item
                else self.title_cache.get(item.get("session"))
                or ui.text(MODES[item["mode"]])
            ),
            "title_pending": bool(
                item.get("native_title") and item.get("session") not in self.title_cache
            ),
            **({"unread": True} if item.get("unread") else {}),
            **(
                {"created": item["created"]}
                if isinstance(item.get("created"), (int, float))
                else {}
            ),
            "active": active(item),
        }

    def latest(self, mode):
        """The conversation of this mode the user wrote in last, from all of them, for the phone's widgets.
        The history listing shows only the newest-created 100, which an older conversation continued since
        may have left."""
        listed = {entry["id"]: entry for entry in self.listing()}
        with self.lock:
            items = [
                item
                for item in reversed(list(self.items.values()))
                if item["mode"] == mode
            ]
            if not items:
                return None
            item = max(items, key=active)  # On a tie, the newest-created one.
            return listed.get(item["id"]) or self._entry(item)

    def park(self, chat, session, forms):
        """Saves each open engine question, then closes it there. The engine holds a waiting question
        only in memory; the saved copy outlives restarts, and the answer later continues as a new turn."""
        if not forms:
            return
        with self.lock:
            item = self.items[chat]
            questions = item.setdefault("questions", [])
            known = {entry["id"]: entry for entry in questions}
            additions = [
                {
                    "id": form["id"],
                    "form": form,
                    "after": None,
                    "language": chat_language(item, latest=True),
                }
                for form in forms
                if form["id"] not in known
            ]
            if additions:
                self.capacity(additions)
                questions.extend(additions)
            for entry in questions:
                if entry["id"] in {form["id"] for form in forms}:
                    entry["parked"] = True
            self.save()  # Saved before closing, so a crash in between loses nothing.
        for form in forms:
            if close_question(self.chamber, session, form["id"]) is False:
                with self.lock:
                    next(
                        entry
                        for entry in self.items[chat]["questions"]
                        if entry["id"] == form["id"]
                    ).pop("parked", None)
                    self.save()

    def post(self, item, form, anchor):
        """Saves a code-authored question like a parked engine question; it replaces any earlier unanswered one.
        Callers hold the lock and save."""
        questions = item.setdefault("questions", [])
        for entry in questions:
            if entry.get("code") and "answer" not in entry:
                entry.setdefault("skipped", form["id"])
        questions.append(
            {
                "id": form["id"],
                "form": form,
                "code": True,
                "parked": True,
                "after": anchor,
                "created": time.time(),
                "language": chat_language(item, latest=True),
            }
        )
        if form["setup"] != "consent":
            setup_flow.posted(self.runtime, item["id"], form)

    def note(self, item, text, anchor):
        item.setdefault("notes", []).append(
            {
                "id": "note-" + secrets.token_hex(8),
                "text": text,
                "after": anchor,
                "created": time.time(),
                "language": chat_language(item, latest=True),
            }
        )

    def anchor(self, item, messages=None):
        """The transcript message a code-authored entry follows; None before the conversation has one."""
        if not item.get("session"):
            return None
        if messages is None:
            messages = self.chamber.control(
                "session.messages", sessionId=item["session"], limit=100
            )["messages"]
        return next(
            (
                entry["id"]
                for entry in reversed(messages)
                if entry.get("role") in ("user", "assistant")
                and isinstance(entry.get("text"), str)
            ),
            None,
        )

    def hold(self, item):
        """Keeps the newest turn on the page instead of sending it. Before storage consent every conversation
        asks for it first; a blank Initialize start opens with setup's first question. Callers hold the lock."""
        turn = item["turns"][-1]
        if not setup_flow.consented(self.runtime):
            anchor = self.anchor(item)
            turn.update(local=True, after=anchor)
            with setup_flow.speaking(turn["language"]):
                self.post(item, setup_flow.consent_form(), anchor)
            return True
        if (
            item["mode"] == "initialize"
            and len(item["turns"]) == 1
            and is_setup_start(turn)
        ):
            return self.open_setup(item)
        return False

    def open_setup(self, item):
        """Asks setup's first question in code wording; the secretary joins when the user answers."""
        item["turns"][-1]["local"] = True
        setup_flow.begin(self.runtime, item["id"])
        with setup_flow.speaking(chat_language(item, latest=True)):
            self.post(
                item, setup_flow.fallback(self.runtime, item["id"], record=False), None
            )
        return True

    def consent(self, item, question, answer):
        """Applies the storage consent answer. Agreeing continues the held request; declining saves nothing."""
        question.update(answer=answer, local_answer=True, answered=time.time())
        if answer.get("consent") != "agree":
            self.note(
                item,
                ui.text(setup_guides.DECLINED, lang=question["language"]),
                question["after"],
            )
            return
        setup_flow.agree(self.runtime, item["id"])
        held = [turn for turn in item["turns"] if turn.get("local")]
        requests = [turn for turn in held if not is_setup_start(turn)]
        if not requests and item["mode"] == "initialize":
            self.open_setup(item)
            return
        requests = requests or held[-1:]
        request = requests[-1]
        if len(requests) > 1:
            # Everything sent while consent was pending reaches the secretary as one turn, in order. The newest
            # turn carries it and keeps the earlier IDs, so a retried send stays idempotent.
            request.update(
                text="\n\n".join(turn["text"] for turn in requests if turn["text"]),
                attachments=[
                    entry for turn in requests for entry in turn.get("attachments", [])
                ],
                joined=[turn["id"] for turn in requests[:-1]],
            )
            # Messages from different pages (or from the widget and a page) share one turn now, so
            # website settings cannot tell which page asked.
            if len({turn.get("page") for turn in requests}) > 1:
                request.update(mixed=True)
                request.pop("page", None)
            item["turns"] = [
                turn for turn in item["turns"] if turn["id"] not in request["joined"]
            ]
        request.pop("local")
        request.pop("after", None)
        item["state"] = "starting"
        threading.Thread(
            target=self.dispatch,
            args=(item["id"], request["id"], request["text"], not item.get("session")),
            daemon=True,
        ).start()

    def local_history(self, item, messages, complete):
        """Places what never reached the engine: held messages, code-authored questions once answered or replaced,
        their answers kept here, and notes. Each follows the transcript message it came after."""
        entries = []
        for turn in item["turns"]:
            if turn.get("local"):
                entries.append(
                    (
                        turn.get("after"),
                        turn.get("created", item["created"]),
                        {
                            "id": "held:" + turn["id"],
                            "role": "user",
                            "text": self.turn_text(item, turn),
                            "attachments": self.turn_attachments(turn),
                            "turn": turn["id"],
                        },
                    )
                )
        for entry in item.get("questions", []):
            if (
                not entry.get("code")
                or "answer" not in entry
                and "skipped" not in entry
            ):
                continue
            language = entry["language"]
            entries.append(
                (
                    entry["after"],
                    entry["created"],
                    {
                        "id": "question:" + entry["id"],
                        "role": "assistant",
                        "kind": "question" if "answer" in entry else "skipped",
                        "language": language,
                        "text": question_text(entry["form"], language),
                    },
                )
            )
            if entry.get("local_answer"):
                entries.append(
                    (
                        entry["after"],
                        entry["answered"],
                        {
                            "id": "answer:" + entry["id"],
                            "role": "user",
                            "kind": "answer",
                            "language": language,
                            "text": answer_text(
                                entry["form"], entry["answer"], language
                            ),
                        },
                    )
                )
        for entry in item.get("notes", []):
            entries.append(
                (
                    entry["after"],
                    entry["created"],
                    {
                        "id": entry["id"],
                        "role": "assistant",
                        "kind": "note",
                        "language": entry["language"],
                        "text": entry["text"],
                    },
                )
            )
        anchors = {entry["id"] for entry in messages}
        additions = {}
        for anchor, _, entry in sorted(entries, key=lambda entry: entry[1]):
            if anchor in anchors or anchor is None and complete:
                additions.setdefault(anchor, []).append(entry)
        result = list(additions.get(None, []))
        for entry in messages:
            result.append(entry)
            result.extend(additions.get(entry["id"], []))
        return result

    def setup_tick(self, chat, item, messages):
        """After the secretary's turn ends in an Initialize chat: show the question it asked through setup,
        otherwise ask the current step in code wording; once setup is done, add the more-features note.
        `messages` is the transcript when already read."""
        state = (
            setup_flow.load(self.runtime, chat)
            if item["mode"] == "initialize"
            else None
        )
        if state is None or state["phase"] == "done" and state.get("hinted"):
            return
        anchor = self.anchor(item, messages)
        with setup_flow.speaking(chat_language(item, latest=True)):
            form = state.get("pending") or setup_flow.fallback(self.runtime, chat)
            hint = None if form else setup_flow.hint(self.runtime, chat)
        if not form and not hint:
            return
        with self.lock:
            item = self.items[chat]
            if parked_forms(item.get("questions", [])) or item["state"] in (
                "starting",
                "uncertain",
            ):
                return
            if form:
                self.post(item, form, anchor)
            else:
                self.note(item, hint, anchor)
            self.save()

    def start(self, body, arrived=None):
        if (
            set(body) - {"source", "page", "page_hash", "targets"}
            not in ({"id", "mode", "text"}, {"id", "mode", "text", "attachments"})
            or body["mode"] not in NEW_MODES
            or body.get("source", "widget") != "widget"
        ):
            raise ValueError("Start a Secretary conversation")
        chat, text = identifier(body["id"]), message(body["text"])
        attachments = [self.uploads.get(value) for value in attachment_ids(body)]
        with self.lock:
            item = self.items.get(chat)
            # A conversation holding only the notice that this first message never arrived is
            # taken over: it did arrive after all, its dispatch having timed out on the way.
            if item and (item["turns"] or item.get("dropped", {}).get("id") != chat):
                first = item["turns"][0] if item["turns"] else None
                if (
                    not first
                    or item["mode"] != body["mode"]
                    or chat not in first.get("joined", ())
                    and (
                        first["text"] != text
                        or first.get("attachments", []) != attachments
                    )
                ):
                    raise ValueError(
                        "Request ID already belongs to another conversation"
                    )
                return {"chat": chat}
            if not self.chamber:
                raise ValueError("The secretary is not connected")
            if len(self.items) >= 500 and not item:
                raise ValueError("Conversation storage needs administrator archival")
            self.capacity({"text": text, "attachments": attachments})
            taken = item  # The notice-only conversation this takes over, if any.
            item = {
                "id": chat,
                "mode": body["mode"],
                "title": ui.text(MODES[body["mode"]]),
                "native_title": True,
                "state": "starting",
                "turns": [
                    {
                        "id": chat,
                        "text": text,
                        "attachments": attachments,
                        "language": ui.current(),
                        "model": site_models.current(),
                    }
                    # The phone's chat widget has no page to change settings on.
                    | ({"source": "widget"} if body.get("source") else {})
                    | widget_targets(body)
                    | page_mark(body)
                ],
                "created": time.time(),
            } | ({"arrived": arrived} if arrived else {})
            self.items[chat] = item
            try:
                if self.hold(item):
                    item["state"] = "idle"
                    self.save()
                    return {"chat": chat}
                self.save()  # Save intent before any model request; never blindly replay.
            except Exception:
                # Unsaved, so a retry must start it, not find it already started.
                if taken:
                    self.items[chat] = taken
                else:
                    del self.items[chat]
                raise
            threading.Thread(
                target=self.dispatch, args=(chat, chat, text, True), daemon=True
            ).start()
        return {"chat": chat}

    def outreach(self, body):
        """The administrator's exact words, delivered in the secretary's voice; no model runs until the user replies."""
        if set(body) - {"title"} != {"id", "text"}:
            raise ValueError("Send an id and the message text")
        chat, text = identifier(body["id"]), message(body["text"])
        title = " ".join(str(body.get("title") or "").split())[
            :160
        ]  # Empty: the default follows the account language.
        if not text:
            raise ValueError("Write the message first")
        with self.lock:
            if chat in self.items:
                item = self.items[chat]
                if item.get("opening", {}).get("text") != text:
                    raise ValueError(
                        "Request ID already belongs to another conversation"
                    )
                return {"chat": chat}
            if len(self.items) >= 500:
                raise ValueError("Conversation storage needs administrator archival")
            self.capacity({"text": text, "title": title})
            now = time.time()
            self.items[chat] = {
                "id": chat,
                "mode": "secretary",
                "title": title,
                "state": "idle",
                "turns": [],
                "opening": {
                    "id": "opening-" + chat,
                    "text": text,
                    "language": ui.current(),
                    "created": now,
                },
                "unread": True,
                "created": now,
            }
            self.save()
        return {"chat": chat}

    def engine_busy(self, item):
        """The engine's own view of the session: parked questions are closed there, so busy means a reply
        is still being written. Unsure counts as busy, so website settings fail closed."""
        if not item.get("session") or not self.chamber:
            return False
        try:
            status = self.chamber.control("session.status", sessionId=item["session"])
            return status["sessionStatus"]["type"] != "idle"
        except Exception:
            return True

    def setting_applied(self, chat, seq, body):
        """The gateway's report on a widget request it claimed and wrote."""
        from goodmorning.web import website_settings

        self.get(chat)
        return website_settings.applied(self.runtime, chat, seq, body)

    def claim_setting(self, chat, seq, body):
        """A page's one-time claim of a website settings request, refused until its reply has finished."""
        from goodmorning.web import website_settings

        # Only the engine's finished reply counts: one paused on a question or permission is still going.
        finished = self.status(chat, include_messages=False)["state"] == "idle"
        return website_settings.claim(self.runtime, chat, seq, body, finished)

    def seen(self, chat):
        with self.lock:
            self.get(chat)
            if self.items[chat].pop("unread", None):
                self.save()
        return {"seen": True}

    def send(self, chat, body, arrived=None):
        if (
            set(body) - {"source", "page", "page_hash", "targets"}
            not in ({"id", "text"}, {"id", "text", "attachments"})
            or body.get("source", "widget") != "widget"
        ):
            raise ValueError("Invalid message")
        request, text = identifier(body["id"]), message(body["text"])
        attachments = [self.uploads.get(value) for value in attachment_ids(body)]
        if not text and not attachments:
            raise ValueError("Write a reply first")
        with self.lock:
            self.get(chat)
            item = self.items[chat]
            old = next(
                (
                    turn
                    for turn in item["turns"]
                    if request in (turn["id"], *turn.get("joined", ()))
                ),
                None,
            )
            if old:
                if not old.get("joined") and (
                    old["text"] != text or old.get("attachments", []) != attachments
                ):
                    raise ValueError("Request ID already belongs to another message")
                return {"chat": chat}
            status = self.status(chat)
            state = status["state"]
            # A parked question makes the chat look idle while the engine may still be writing.
            busy = state in ("running", "starting") or (
                state == "waiting" and self.engine_busy(item)
            )
            if state == "waiting":
                if status["permissions"]:
                    raise ValueError("Answer the pending question first")
                state = "idle"  # A new message skips the saved questions; the engine already closed them.
            if state == "uncertain":
                raise ValueError(
                    "Checking whether your last message reached your secretary. Try again in a moment."
                )
            if state == "unavailable":
                raise ValueError(
                    "The secretary connection is unavailable. Your conversation is preserved. Try again in a moment."
                )
            if state not in ("idle", "running", "starting"):
                raise ValueError(
                    "Wait for the secretary or answer the pending question"
                )
            if len(item["turns"]) >= 200:
                raise ValueError("Start a new conversation to keep context bounded")
            self.capacity({"text": text, "attachments": attachments})
            # A secretary-opened conversation has no session until the user's first reply. After a
            # first message that never reached the engine, the next one opens the conversation
            # again. A first message still being opened ('starting') is awaited instead.
            first = item["state"] == "idle" and all(
                turn.get("undelivered") or turn.get("local") for turn in item["turns"]
            )
            turn = (
                {
                    "id": request,
                    "text": text,
                    "attachments": attachments,
                    "language": ui.current(),
                    "model": site_models.current(),
                    "created": time.time(),
                }
                | ({"arrived": arrived} if arrived else {})
                | ({"source": "widget"} if body.get("source") else {})
                | widget_targets(body)
                | page_mark(body)
                # Sent while a reply runs: website settings from then on cannot tell which message asked.
                | ({"interrupt": True} if busy else {})
            )
            item["turns"].append(turn)
            if busy:
                from goodmorning.web import website_settings

                website_settings.invalidate(
                    self.runtime, chat, [old["id"] for old in item["turns"][:-1]]
                )
            for entry in item.get("questions", []):
                if entry.get("parked") and "answer" not in entry:
                    entry.setdefault("skipped", request)
            item.pop("unread", None)
            # The same message arriving after all, or one that reached the gateway later, replaces the
            # notice; an older queued message delivered late leaves a newer one in place.
            dropped = item.get("dropped")
            if dropped and (
                dropped["id"] == request or arrival(turn) > dropped["created"]
            ):
                del item["dropped"]
            if self.hold(item):
                self.save()
                return {"chat": chat}
            item["state"] = "starting"
            self.save()
            threading.Thread(
                target=self.dispatch,
                args=(item["id"], request, text, first),
                daemon=True,
            ).start()
        return {"chat": chat}

    def drop(self, chat, body):
        """The gateway's word that a queued message never reached this backend: refused when its turn
        came, or `expired` after waiting too long. Kept beside the turns, which only the engine's own
        dispatch changes, and shown as not sent until the next message. A first message that never
        arrived leaves a conversation holding just it, so it can be sent again from there."""
        if (
            set(body) - {"mode", "attachments"} != {"id", "text", "reason", "created"}
            or body["reason"] not in ("refused", "expired")
            or not isinstance(body["created"], (int, float))
        ):
            raise ValueError("Invalid dropped message")
        request, text = identifier(body["id"]), message(body["text"])
        files = body.get("attachments", [])
        if not isinstance(files, list) or len(files) > DROPPED_FILES:
            raise ValueError("Invalid dropped message")
        attachments = []
        for file in files:
            if (
                not isinstance(file, dict)
                or set(file) != {"id", "name", "size"}
                or not isinstance(file["name"], str)
                or len(file["name"]) > DROPPED_NAME_CHARS
                or not isinstance(file["size"], int)
                or not 0 <= file["size"] <= MAX_UPLOAD_BYTES
            ):
                raise ValueError("Invalid dropped message")
            identifier(file["id"])
            try:
                attachments.append(self.uploads.get(file["id"]))
            except ValueError:
                # Expired since it was queued: the gateway's copy of its name and size shows it as
                # deleted, so Send again can't quietly go without it.
                attachments.append(dict(file))
        dropped = {
            "id": request,
            "text": text,
            "attachments": attachments,
            "reason": body["reason"],
            "created": body["created"],
            "language": ui.current(),
        }
        with self.lock:
            identifier(chat)
            item = self.items.get(chat)
            new, previous = item is None, (item or {}).get("dropped")
            if item is None:
                if body.get("mode") not in NEW_MODES:
                    raise ValueError("Unknown conversation")
                if len(self.items) >= 500:
                    raise ValueError(
                        "Conversation storage needs administrator archival"
                    )
                item = self.items[chat] = {
                    "id": chat,
                    "mode": body["mode"],
                    "title": ui.text(MODES[body["mode"]]),
                    "native_title": True,
                    "state": "idle",
                    "turns": [],
                    "created": body["created"],
                }
            # The gateway sends again until it hears back, so this may be a replay: it changes
            # nothing once the message arrived after all, or anything that reached the gateway
            # later was written there. `created` is when this one reached the gateway.
            elif (
                any(
                    request in (turn["id"], *turn.get("joined", ()))
                    or arrival(turn) > body["created"]
                    for turn in item["turns"]
                )
                or arrival(item) > body["created"]
                or item.get("dropped", {}).get("created", 0) > body["created"]
                or item.get("dropped", {}).get("id") == request
            ):
                return {"chat": chat}
            self.capacity(dropped)
            item["dropped"] = dropped
            try:
                self.save()
            except Exception:
                # Unsaved, so the gateway's retry must find it missing, not acknowledge it.
                if new:
                    del self.items[chat]
                elif previous:
                    item["dropped"] = previous
                else:
                    del item["dropped"]
                raise
        return {"chat": chat}

    def dispatch(self, chat_id, turn_id, text, first):
        try:
            refresh = False
            with self.lock:
                item = self.items.get(chat_id)
                if item is None:
                    return
                turn = next(
                    (entry for entry in item["turns"] if entry["id"] == turn_id), None
                )
                if turn is None:
                    return
                selected = turn.get("language", "en")
                chosen = turn.get("model", site_models.DEFAULT)
                attachments = list(turn.get("attachments", []))
                # Website settings follow the page the message came from (docs/settings.md).
                source = (
                    "Android chat widget"
                    if turn.get("source") == "widget"
                    else self.source
                )
                targets = turn.get("targets") or {}
                mode = item["mode"]
                runtime = self.runtime
                opening = item.get("opening") if first else None
            if first:
                # A custom title disables the engine's built-in AI title generation.
                result = self.chamber.control("session.create")
                session = result["sessionId"]
                if not re.fullmatch("ses[A-Za-z0-9_]+", session):
                    raise ValueError("Invalid session")
                with self.lock:
                    item = self.items.get(chat_id)
                    if item is None:
                        return
                    item["session"] = session
                    self.save()
            else:
                # A follow-up sent while the first dispatch is still opening
                # has no session yet. Wait briefly rather than failing the
                # interrupt; the opening dispatch creates it.
                session = None
                for _ in range(100):
                    with self.lock:
                        item = self.items.get(chat_id)
                        if item is None:
                            return
                        session = item.get("session")
                    if session:
                        break
                    time.sleep(0.1)
                if not session:
                    raise ValueError(
                        "Wait for the secretary or answer the pending question"
                    )
                refresh = self.chamber.relocate(session)
            # The secretary agent (.opencode/agents) is denied reading source code and tests.
            # A session keeps the agent last set on it, and chats created before this agent
            # existed run as build, so set it before every turn.
            self.chamber.request(
                f"/api/session/{session}/agent", {"agent": "secretary"}
            )
            site_models.apply_to_session(self.chamber, session, chosen)
            # Older To-do/Eureka chats continue under the Secretary workflow.
            prompt = (
                f"/{mode if mode in NEW_MODES else 'secretary'}\nBrowser chat: {chat_id}\nRuntime: {runtime}\n"
                if first or refresh
                else ""
            )
            if refresh:
                prompt += "Workflow refresh: true\n"
            prompt += (
                f"Native session ID: {session}\n"
                "Use this ID for --session and calendar --actor; browser chat/message IDs are not session IDs.\n"
            )
            from goodmorning.runtime_files import profile_fields

            fields = profile_fields(runtime)
            tone = fields.get("secretary_tone")
            tone_context = {
                "value": tone or "warm and helpful",
                "source": "saved" if tone else "default",
            }
            prompt += (
                f"Website language: {selected}\n"
                f"Secretary tone at request start: {json.dumps(tone_context, ensure_ascii=False)}\n"
                # The model otherwise opens with "I'll read the required contracts first" (#414).
                "Text before your first tool call, if any, is one short acknowledgment of the message below in the website language, "
                "never about reading your own instructions.\n"
            )
            if fields.get("user_name"):
                prompt += f"Call the user: {json.dumps(fields['user_name'], ensure_ascii=False)}\n"
            if opening:
                prompt += f"Secretary opening: {json.dumps(opening['text'], ensure_ascii=False)}\n"
            if source:
                prompt += f"Sent from: {source}\n"
            # The account's names as listed, for settings from the widget, which has no page to show them.
            for key, label in (
                ("devices", "Devices with notifications"),
                ("phones", "Linked phones"),
            ):
                if key in targets:
                    names = [entry["name"] for entry in targets[key]]
                    prompt += f"{label}: {', '.join(names) or 'none'}\n"
            prepared = None
            if mode != "initialize":
                if first or refresh:
                    from goodmorning.records import workflow as secretary_workflow

                    try:
                        prepared = secretary_workflow.secretary_context(
                            runtime, website_language=selected
                        )
                    except Exception:
                        logging.getLogger(__name__).warning(
                            "Failed to build server-side secretary context for chat %s",
                            chat_id,
                            exc_info=True,
                        )
                        prepared = None
                elif fields.get("timezone"):
                    from goodmorning.briefings.briefing_day import briefing_day

                    try:
                        tz = ZoneInfo(fields["timezone"])
                        local_now = dt.datetime.now(tz)
                        current_day = briefing_day(fields["timezone"], local_now)
                        if local_now.date().isoformat() != current_day:
                            prompt += (
                                f"Current date: {current_day} "
                                f"(after midnight: {local_now.date().isoformat()})\n"
                            )
                        else:
                            prompt += f"Current date: {current_day}\n"
                    except Exception:
                        pass
            prompt += f"\n{text}"
            if mode == "initialize":
                setup_flow.begin(runtime, chat_id)
                step = setup_flow.receipt(
                    runtime, chat_id, session, selected, contract=first or refresh
                )
                prompt += "\n\nSetup step: " + json.dumps(
                    step, ensure_ascii=False, separators=(",", ":")
                )
            elif prepared is not None:
                prompt += "\n\nPrepared context: " + json.dumps(
                    prepared, ensure_ascii=False, separators=(",", ":")
                )
            if attachments:
                # Distinguish file-only turns with identical text when matching
                # acknowledged messages and restoring their attachment labels.
                prompt += f"\n\nBrowser message: {turn_id}"
            prompt = prompt.strip()
            with self.lock:
                item = self.items.get(chat_id)
                if item is None:
                    return
                turn = next(
                    (entry for entry in item["turns"] if entry["id"] == turn_id), None
                )
                if turn is None:
                    return
                turn["prompt_hash"] = hashlib.sha256(prompt.encode()).hexdigest()
                self.save()
            if attachments:
                # session.send carries text only; files need the prompt API's `files` field.
                result = self.chamber.request(
                    f"/api/session/{session}/prompt",
                    {
                        "text": prompt,
                        "files": self.uploads.files(
                            [entry["id"] for entry in attachments]
                        ),
                    },
                )
                receipt = result.get("data", {})
                if not isinstance(receipt.get("id"), str) or not receipt["id"]:
                    raise ValueError("Message dispatch was not confirmed")
            else:
                result = self.chamber.control(
                    "session.send", sessionId=session, prompt=prompt
                )
                if result.get("promptDispatched") is not True:
                    raise ValueError("Message dispatch was not confirmed")
            with self.lock:
                item = self.items.get(chat_id)
                if item is None:
                    return
                item["state"] = "running"
                # Website settings belong to the newest turn the engine accepted (website_settings.py).
                for entry in item["turns"]:
                    if entry["id"] == turn_id:
                        entry["accepted"] = time.time()
                self.save()
        except Exception:
            with self.lock:
                item = self.items.get(chat_id)
                if item is None:
                    return
                # A stale dispatch must not mark a newer interrupt as uncertain.
                if item["turns"] and item["turns"][-1]["id"] != turn_id:
                    self.save()
                    return
                item.update(state="uncertain", uncertain_since=time.time())
                self.save()

    def settle(self, chat):
        """Resolve uncertain delivery from the engine's own transcript, never by replaying it.
        An acknowledged prompt continues; one the engine never received is marked not sent,
        and an answer that never arrived reopens its saved question."""
        with self.lock:
            item = self.items[chat]
            turn = item["turns"][-1] if item["turns"] else None
            session = item.get("session")
            prompt = turn and turn.get("prompt_hash")
            # Identical prompts (two plain "Yes" replies) each need their own acknowledgment.
            needed = sum(
                entry.get("prompt_hash") == prompt and not entry.get("undelivered")
                for entry in item["turns"]
            )
            waited = time.time() - item.get("uncertain_since", 0)
        # The prompt hash is saved before sending and the session before the prompt is built.
        delivered = False
        if session and prompt:
            if not self.chamber:
                return
            page = self.chamber.request(
                f"/api/session/{session}/message?type=user&limit=200&order=desc"
            )
            delivered = (
                sum(
                    entry.get("type") == "user"
                    and isinstance(entry.get("text"), str)
                    and hashlib.sha256(entry["text"].strip().encode()).hexdigest()
                    == prompt
                    for entry in page["data"]
                )
                >= needed
            )
            if not delivered:
                status = self.chamber.control("session.status", sessionId=session)[
                    "sessionStatus"
                ]["type"]
                if status != "idle" or waited < DELIVERY_GRACE:
                    return
        with self.lock:
            item = self.items[chat]
            if (
                item["state"] != "uncertain"
                or (item["turns"][-1] if item["turns"] else None) is not turn
            ):
                return
            item.pop("uncertain_since", None)
            if delivered:
                item["state"] = "running"
                turn["accepted"] = time.time()
            else:
                item["state"] = "idle"
                question = next(
                    (
                        entry
                        for entry in item.get("questions", [])
                        if turn and entry["id"] == turn.get("answer")
                    ),
                    None,
                )
                if question:
                    item["turns"].remove(turn)
                    question.pop("answer")
                    question["unsent"] = True
                elif turn:
                    turn["undelivered"] = True
            self.save()

    def status(self, chat, *, include_messages=True, limit=100):
        if not isinstance(limit, int) or not 100 <= limit <= 1000:
            raise ValueError("Invalid history request")
        if self.get(chat)["state"] == "uncertain":
            try:
                self.settle(chat)
            except Exception:
                pass  # Still uncertain; the next status read checks again.
        item = self.get(chat)
        sent = [
            turn
            for turn in item["turns"]
            if not turn.get("undelivered") and not turn.get("local")
        ]
        try:
            from goodmorning.runtime_files import (
                normalize_secretary_name,
                profile_fields,
            )

            secretary_name = (
                normalize_secretary_name(
                    profile_fields(self.runtime).get("secretary_name", "")
                )
                or None
            )
        except (ValueError, OSError):
            secretary_name = None
        result = {
            "chat": chat,
            "mode": item["mode"],
            "state": item["state"],
            "forms": [],
            "permissions": [],
            "language": chat_language(item, latest=True),
            "secretary_name": secretary_name,
            **({"unread": True} if item.get("unread") else {}),
        }
        opening = [opening_message(item["opening"])] if "opening" in item else []
        undelivered = item.get("dropped") or (
            item["turns"][-1]
            if item["turns"] and item["turns"][-1].get("undelivered")
            else None
        )
        if undelivered and include_messages:
            undelivered = {
                "id": "undelivered:" + undelivered["id"],
                "role": "user",
                "kind": "undelivered",
                "text": self.turn_text(item, undelivered),
                "attachments": self.turn_attachments(undelivered),
                "turn": undelivered["id"],
                **(
                    {"reason": "expired"}
                    if undelivered.get("reason") == "expired"
                    else {}
                ),
            }
        if not item.get("session"):
            # Code-authored questions (storage consent, setup's first step) wait here before any session.
            result["forms"] = parked_forms(item.get("questions", []))
            if result["forms"] and item["state"] not in ("starting", "uncertain"):
                result.update(state="waiting", reservation_required=False)
            if include_messages:
                result["messages"] = (
                    opening
                    + self.local_history(item, [], True)
                    + ([undelivered] if undelivered else [])
                )
        expired = False
        if item.get("session") and self.chamber:
            try:
                forms, permissions = self.chamber.pending(item["session"])
                self.park(chat, item["session"], forms)
                with self.lock:
                    questions = [
                        dict(entry) for entry in self.items[chat].get("questions", [])
                    ]
                if include_messages:
                    transcript = self.chamber.control(
                        "session.messages", sessionId=item["session"], limit=limit
                    )
                else:
                    # Queue reconciliation must not depend on a renderable transcript.
                    # Confirm the latest user turn was accepted before releasing idle work.
                    status = self.chamber.control(
                        "session.status", sessionId=item["session"]
                    )
                    page = self.chamber.request(
                        f"/api/session/{item['session']}/message?type=user&limit=1&order=desc"
                    )
                    transcript = {
                        **status,
                        "messages": [
                            {**entry, "role": "user"}
                            for entry in page["data"]
                            if entry.get("type") == "user"
                        ],
                    }
                # A chat whose only message was never sent has no turn to wait for.
                last_prompt = sent[-1].get("prompt_hash") if sent else None
                seen = not sent or any(
                    entry.get("role") == "user"
                    and isinstance(entry.get("text"), str)
                    and hashlib.sha256(entry["text"].strip().encode()).hexdigest()
                    == last_prompt
                    for entry in transcript["messages"]
                )
                if (
                    transcript["sessionStatus"]["type"] == "idle"
                    and seen
                    and not parked_forms(questions)
                    and not permissions
                    and item["state"] not in ("starting", "uncertain")
                ):
                    self.setup_tick(
                        chat, item, transcript["messages"] if include_messages else None
                    )
                    item = self.get(chat)
                    questions = [dict(entry) for entry in item.get("questions", [])]
                messages = []
                originals, matched_turns = {}, {}
                for turn in sent:
                    originals.setdefault(turn.get("prompt_hash"), []).append(turn)
                # Match from the newest end of the bounded window. Repeated text
                # (for example, two "Yes" replies) still belongs to distinct turns.
                for entry in reversed(
                    transcript["messages"] if include_messages else []
                ):
                    if entry.get("role") == "user" and isinstance(
                        entry.get("text"), str
                    ):
                        candidates = originals.get(
                            hashlib.sha256(entry["text"].encode()).hexdigest()
                        )
                        if candidates:
                            matched_turns[entry["id"]] = candidates.pop()
                for entry in transcript["messages"] if include_messages else []:
                    if entry.get("role") not in ("user", "assistant") or not isinstance(
                        entry.get("text"), str
                    ):
                        continue
                    text = entry["text"]
                    attachments = []
                    turn = None
                    if entry["role"] == "user":
                        turn = matched_turns.get(entry["id"])
                        if turn:
                            attachments = self.turn_attachments(turn)
                            text = self.turn_text(item, turn)
                    visible = {
                        "id": entry["id"],
                        "role": entry["role"],
                        "text": text,
                        "attachments": attachments,
                    }
                    question = (
                        next(
                            (
                                saved
                                for saved in questions
                                if saved["id"] == turn.get("answer")
                            ),
                            None,
                        )
                        if turn
                        else None
                    )
                    if question:
                        visible.update(
                            kind="answer",
                            language=question["language"],
                            text=answer_text(
                                question["form"],
                                question["answer"],
                                question["language"],
                            ),
                        )
                    if turn:
                        visible["_turn"] = turn["id"]
                    if entry.get("kind") == "expired":
                        visible.update(kind="expired", _tools=entry["tools"])
                    messages.append(visible)
                messages, shown = expired_questions(
                    messages, questions, result["language"]
                )
                forms = parked_forms(questions)
                receipts = item.get("replied_inputs", [])
                permissions = [
                    permission
                    for permission in permissions
                    if "permission:" + permission["id"] not in receipts
                ]
                result.update(forms=forms, permissions=permissions)
                if include_messages:
                    from .chat_actions import action_history, read_changes

                    with self.lock:
                        aliases = {item["id"], *(turn["id"] for turn in item["turns"])}
                        expected_aliases = len(aliases)
                        for other in self.items.values():
                            if other["id"] != item["id"]:
                                aliases.difference_update(
                                    (
                                        other["id"],
                                        *(turn["id"] for turn in other["turns"]),
                                    )
                                )
                    changes, unavailable = read_changes(
                        self.runtime, item["session"], aliases=aliases
                    )
                    unavailable = unavailable or len(aliases) != expected_aliases
                    # Saved questions show at their own place in the transcript, and their answers as turns.
                    history = question_history(
                        messages,
                        [
                            entry
                            for entry in questions
                            if entry["id"] not in shown and not entry.get("parked")
                        ],
                        {form["id"] for form in forms},
                        not transcript["more"],
                    )
                    history = self.local_history(item, history, not transcript["more"])
                    result.update(
                        messages=opening
                        + action_history(history, changes, sent, item["created"])
                        + ([undelivered] if undelivered else []),
                        action_history_unavailable=unavailable,
                        history_limited=transcript["more"],
                    )
                if (forms or permissions) and item["state"] not in (
                    "starting",
                    "uncertain",
                ):
                    result["reservation_required"] = False
                expired = (
                    include_messages
                    and bool(messages)
                    and messages[-1].get("kind") == "expired"
                )
                if item["state"] not in ("starting", "uncertain"):
                    state = transcript["sessionStatus"]["type"]
                    result["state"] = (
                        "waiting"
                        if forms or permissions
                        else "idle"
                        if state == "idle" and seen
                        else "running"
                        if state in ("busy", "idle", "retry")
                        else "uncertain"
                    )
            except Exception:
                result["state"] = "unavailable"
        with self.lock:
            if self.title_states.get(chat) != result["state"] and result["state"] in (
                "idle",
                "waiting",
            ):
                self.titles_checked = float("-inf")
            self.title_states[chat] = result["state"]
        result["label"] = {
            "starting": "Opening your conversation",
            "running": "Your secretary is working",
            "waiting": "Your answer didn’t reach your secretary. Please answer again."
            if any(
                entry.get("unsent") and "answer" not in entry and "skipped" not in entry
                for entry in item.get("questions", [])
            )
            else "Your secretary needs your answer",
            "idle": "Your secretary’s question expired. Send a message to continue."
            if expired
            else "Your last message wasn’t sent. Send it again or write a new one."
            if undelivered
            else "Ready for your reply",
            "uncertain": "Checking whether your last message reached your secretary…",
            "unavailable": "The secretary connection is unavailable. Your conversation is preserved.",
        }[result["state"]]
        result["label"] = ui.text(result["label"])
        return result

    def turn_text(self, item, turn):
        language = turn.get("language", "en")
        return turn["text"] or (
            ""
            if turn.get("attachments")
            else ui.text(
                "Start {mode}",
                lang=language,
                mode=ui.text(MODES[item["mode"]], lang=language).lower(),
            )
        )

    def turn_attachments(self, turn):
        attachments = [dict(attachment) for attachment in turn.get("attachments", [])]
        for attachment in attachments:
            try:
                mime = self.uploads.get(attachment["id"]).get("mime")
            except ValueError:
                # Expired after 30 days; the chat keeps its name and size.
                attachment.pop("mime", None)
                attachment["removed"] = True
                continue
            except OSError:
                continue
            if mime:
                attachment["mime"] = mime
        return attachments

    def reply(self, chat, category, request, body):
        with self.lock:
            item = self.get(chat)
            if category == "form" and any(
                entry["id"] == request and entry.get("code")
                for entry in item.get("questions", [])
            ):
                return self.answer(chat, item.get("session"), [], request, body)
            if (
                not item.get("session")
                or category not in ("form", "permission")
                or not self.chamber
            ):
                raise ValueError("Invalid reply target")
            if category + ":" + request in item.get("replied_inputs", []):
                return {"answered": True} | (
                    self.answer_owner(item, chat, request, body)
                    if category == "form"
                    else {}
                )
            forms, permissions = self.chamber.pending(item["session"])
            if category == "form":
                return self.answer(chat, item["session"], forms, request, body)
            if not any(entry["id"] == request for entry in permissions):
                raise ValueError(
                    "This request is no longer pending in this conversation"
                )
            if body.get("decision") not in ("once", "reject"):
                raise ValueError("Only one-time approval or rejection is allowed")
            self.chamber.request(
                f"/api/session/{item['session']}/permission/{request}/reply",
                {"decision": body["decision"]},
            )
            self.items[chat].setdefault("replied_inputs", []).append(
                "permission:" + request
            )
            self.save()
        return {"answered": True}

    def answer(self, chat, session, forms, request, body):
        """Delivers an answer to a saved question as a new turn of the same session. The answer and its
        turn are saved together before dispatch, so a retried or second answer never sends twice."""
        if session:
            self.park(
                chat, session, forms
            )  # An answer can arrive before any read saved the question.
        with self.lock:
            item = self.items[chat]
            question = next(
                (
                    entry
                    for entry in item.get("questions", [])
                    if entry["id"] == request and entry.get("parked")
                ),
                None,
            )
            if question is None or "skipped" in question:
                raise ValueError(
                    "This request is no longer pending in this conversation"
                )
            if "answer" in question:
                return {"answered": True} | self.answer_owner(item, chat, request, body)
            if item["state"] in ("starting", "uncertain"):
                raise ValueError(
                    "Wait for the secretary or answer the pending question"
                )
            answer = valid_answer(question["form"], body.get("answer"))
            mark = page_mark(body)
            if question["form"].get("setup") == "consent":
                self.consent(item, question, answer)
                self.save()
                return {"answered": True}
            if len(item["turns"]) >= 200:
                raise ValueError("Start a new conversation to keep context bounded")
            text = model_answer(question["form"], answer)
            self.capacity({"answer": answer, "text": text})
            turn = answer_turn(chat, request)
            # Only what the user typed, never the question's wording or options, can carry a phone link code.
            typed = [
                value
                for field in question["form"]["fields"]
                for value in (
                    answer.get(field["key"])
                    if isinstance(answer.get(field["key"]), list)
                    else [answer.get(field["key"])]
                )
                if isinstance(value, str)
                and value
                not in {
                    str(option.get(key))
                    for option in field.get("options", [])
                    for key in ("value", "label")
                }
            ]
            item["turns"].append(
                {
                    "id": turn,
                    "text": text,
                    "answer": request,
                    "typed": typed,
                    "attachments": [],
                    "language": ui.current(),
                    "model": site_models.current(),
                    "created": time.time(),
                }
                | mark
                | ({"interrupt": True} if session and self.engine_busy(item) else {})
            )
            if item["turns"][-1].get("interrupt"):
                from goodmorning.web import website_settings

                website_settings.invalidate(
                    self.runtime, chat, [old["id"] for old in item["turns"][:-1]]
                )
            question["answer"] = answer
            question.pop("unsent", None)
            item["state"] = "starting"
            self.save()
            # Choices such as keep, skip or picked countries are saved here; the secretary words the next question.
            if question.get("code") and setup_flow.apply_form(
                self.runtime, chat, question, answer
            ):
                item["turns"][-1]["text"] = text = (
                    text + " Setup already saved these answers."
                )
                self.save()
            threading.Thread(
                target=self.dispatch, args=(chat, turn, text, not session), daemon=True
            ).start()
        # The page that answered applies settings requested in reply to it (chat-settings.js).
        return {"answered": True, "turn": turn, "owner": bool(mark)}

    @staticmethod
    def answer_owner(item, chat, request, body):
        """A repeated answer keeps its turn; only the page that first sent it owns that turn's settings."""
        turn = answer_turn(chat, request)
        saved = next((entry for entry in item["turns"] if entry["id"] == turn), {})
        mark = page_mark(body)
        return {"turn": turn, "owner": bool(mark) and saved.get("page") == mark["page"]}


def page(
    csrf,
    ready,
    connected,
    secretary_name=None,
    avatar="f1",
    avatar_urls=None,
    timezone="UTC",
    theme="gm",
    profile=None,
):
    if avatar not in AVATAR_IDS and not (
        avatar == "custom" and (avatar_urls or {}).get("custom")
    ):
        avatar = "f1"
    sources = dict(avatar_urls) if avatar_urls else {}
    for entry, files in AVATAR_FILES.items():
        sources.setdefault(
            entry, {variant: "/" + name for variant, name in files.items()}
        )
    config = html.escape(
        json.dumps(
            {
                "csrf": csrf,
                "workspaceScope": hashlib.sha256(
                    ("chat-workspace:" + csrf).encode()
                ).hexdigest(),
                "defaultMode": "secretary" if ready else "initialize",
                "maxUploadBytes": MAX_UPLOAD_BYTES,
                "timezone": timezone,
                "connected": connected,
                "secretary_name": secretary_name,
                "avatar": avatar,
                "avatars": [
                    {"id": entry, **source} for entry, source in sources.items()
                ],
            }
        ),
        quote=True,
    )
    heading = html.escape(secretary_name) if secretary_name else "Your secretary"
    conversation_name = (
        html.escape(secretary_name) if secretary_name else ui.text("Your secretary")
    )
    title = (
        (html.escape(secretary_name) + " — GoodMorning")
        if secretary_name
        else "Your secretary — GoodMorning"
    )
    return (
        '<!doctype html><html lang="en" data-edition="'
        + ("gn" if theme == "gn" else "gm")
        + '"><head><meta charset="utf-8">'
        '<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">'
        "<title>"
        + title
        + "</title>"
        + favicon_links()
        + '<link rel="stylesheet" href="/briefing.css">'
        '<link rel="stylesheet" href="/chat.css"><link rel="stylesheet" href="/avatar.css">'
        '<link rel="stylesheet" href="/scroll-rails.css"><script src="/scroll-rails.js" defer></script></head><body class="chat-page">'
        '<a class="skip-link" href="#conversation">Skip to conversation</a>'
        '<header class="masthead"><a class="wordmark" href="/chat">GoodMorning</a>'
        '<nav class="edition-switch" aria-label="Your desk"><a class="edition-link" href="/gm">Morning</a>'
        '<a class="edition-link" href="/gn">Evening</a><a class="edition-link" href="/schedule">Schedule</a><a class="edition-link" href="/letters">Letters</a><a class="edition-link selected" href="/chat" aria-current="page">Secretary</a>'
        + desk_link(profile or {})
        + "</nav></header>"
        '<main class="chat-layout"><aside class="conversation-sidebar">'
        '<div class="secretary-identity">'
        + avatar_widget(avatar, sources, theme=theme)
        + '<h1 id="secretary-heading">'
        + heading
        + "</h1>"
        '</div><section id="conversation-history" aria-labelledby="history-heading">'
        '<h2 id="history-heading">History conversations</h2>'
        '<nav id="chat-history" aria-label="History conversations"></nav>'
        '<p id="history-notice" role="status">Loading conversations…</p><button id="history-retry" type="button" hidden>Try again</button></section></aside>'
        '<section class="conversation-panel" id="conversation" aria-label="Secretary conversation">'
        '<h2 id="conversation-name" class="chat-visually-hidden" data-content>'
        + conversation_name
        + "</h2>"
        '<header class="chat-topic-header"><div><p class="eyebrow" id="chat-topic-mode" hidden></p><h2 id="chat-topic">New conversation</h2></div>'
        '<button id="new-conversation" type="button"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg><span>New conversation</span></button></header>'
        '<p id="chat-resume-notice" role="status" hidden><span>Started a new conversation after 15 minutes away.</span> <a id="chat-resume" href="/chat">Resume previous conversation</a></p>'
        '<div class="chat-help-row"><button id="chat-help" type="button" aria-controls="chat-guide" aria-expanded="false">'
        '<span class="chat-help-mark" aria-hidden="true">?</span><span>What can I ask?</span></button></div>'
        '<div id="chat-guide" hidden>'
        '<p data-guide="initialize"'
        + (" hidden" if ready else "")
        + "><strong>Initialize</strong> — Set up your secretary for the first time, or review your location, timezone, name and preferences. Existing records and saved work stay intact.</p>"
        '<div data-guide="secretary"'
        + ("" if ready else " hidden")
        + "><p>Everything happens in this one conversation. Just say what you need.</p><ul>"
        "<li><strong>Save a to-do or an idea</strong> <em>“Call the dentist on Friday”</em> <span>Your secretary tells you whether it was saved as a to-do or an idea.</span></li>"
        "<li><strong>Plan and review</strong> <em>“What’s due this week?”</em></li>"
        "<li><strong>Have something checked for you</strong> <em>“Tell me when the train tickets drop under £40”</em></li>"
        "<li><strong>Change your preferences</strong> <em>“I moved to Leeds”</em></li></ul>"
        "<p>When it’s unclear whether you want something saved or done, your secretary asks first. Saving never starts the work, and changes that need your approval are confirmed first.</p></div>"
        "<p>Come back within 15 minutes to continue this conversation. After longer, a new one starts, unless your secretary is still working or waiting for your answer; the old one stays in Previous conversations.</p>"
        "<p>Write naturally; no commands are needed. Enter sends your message; Shift+Enter adds a new line.</p>"
        "<p>Attach files with the paperclip, or paste or drag them in. <span>Up to 50 MB · kept 30 days</span></p></div>"
        '<div id="chat-scroll" role="region" aria-label="Conversation" tabindex="0">'
        '<div id="chat-empty"><img class="chat-empty-figure" src="'
        + html.escape(sources[avatar].get(avatar_variant(theme)) or "", quote=True)
        + '" alt="" width="220" height="220">'
        '<h2 id="chat-welcome"></h2><p id="chat-hint"></p>'
        '<div id="chat-starters"'
        + ("" if ready else " hidden")
        + ' aria-label="Conversation starters">'
        '<button type="button" data-starter>Remind me to…</button><button type="button" data-starter>I had an idea…</button>'
        '<button type="button" data-starter>What’s on this week?</button></div></div>'
        '<div id="chat-earlier" hidden><button type="button" id="chat-earlier-button">Show earlier messages</button>'
        '<p id="chat-earlier-note" hidden>Your earliest messages are too far back to show here.</p></div>'
        '<div id="chat-messages" role="log" aria-label="Conversation messages" aria-live="polite" aria-relevant="additions text"></div>'
        '<p id="chat-action-notice" role="status" hidden data-ui-text="Changes your secretary saved can’t be shown right now. Your conversation is kept."></p>'
        '<div id="chat-questions"></div><p id="chat-status" role="status"></p><p id="request-language-note" role="status"></p></div>'
        '<div class="chat-scroll-tools"><button type="button" id="chat-latest" hidden>Jump to latest</button></div>'
        '<form id="chat-compose"><label for="chat-text" id="compose-label" class="chat-visually-hidden">Your message</label>'
        '<div class="chat-input-row"><button type="button" id="chat-attach" aria-label="Attach files" aria-describedby="upload-note" title="Attach files" disabled>'
        '<svg viewBox="0 0 24 24" width="20" height="20" fill="none" aria-hidden="true"><path d="m8 12 6-6a3 3 0 0 1 4 4l-8 8a5 5 0 0 1-7-7l9-9" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg></button>'
        '<textarea id="chat-text" rows="1" maxlength="8000" placeholder="Your message…" enterkeyhint="send"></textarea>'
        '<button type="submit" id="chat-send" disabled><span class="chat-send-label chat-visually-hidden">Send message</span>'
        '<svg viewBox="0 0 24 24" width="20" height="20" fill="none" aria-hidden="true"><path d="m4 5 16 7-16 7 3-7-3-7Zm3 7h13" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg></button></div>'
        '<input id="chat-files" type="file" multiple hidden><div id="chat-attachments" aria-live="polite"></div>'
        '<p id="upload-note">Up to 50 MB · kept 30 days</p>'
        '</form><p id="chat-error" role="alert"></p>'
        "<noscript>Enable JavaScript to talk with your secretary. Saved briefings remain readable.</noscript></section></main>"
        '<div id="chat-config" hidden data-config="' + config + '"></div>'
        '<script src="/questions.js" defer></script><script src="/avatar.js" defer></script>'
        '<script src="/marked.js" defer></script><script src="/markdown.js" defer></script><script src="/chat-settings.js" defer></script><script src="/chat.js" defer></script></body></html>'
    )
