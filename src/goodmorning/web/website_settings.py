"""Website settings the secretary changes for the user in chat.

The account's runtime holds only the secretary avatar, which this helper changes directly. Everything
else in the header pop-ups belongs to the gateway or to the device the user chats from, which the
secretary cannot reach. For those it records a request bound to the newest conversation turn the
engine accepted, in the engine's own session (OPENCODE_SESSION_ID). Once that turn's reply ends, the
page that sent the turn (its in-memory page token) claims the exact request, once, within a few
minutes, and applies it through the same pop-up controls and checked routes as a tap. Linking a
phone, unlinking one and signing out are never applied by the page: the request becomes a button
the user taps, which is the confirmation, and a link code must be one the user typed. A turn sent
from the phone's chat widget has no page: the gateway holds its token instead and applies the
account-wide changes it stores itself (WIDGET) only on the user's tap of the phone's own confirm
button. Its claim gets the request's one operation ID and deadline; the gateway records the outcome
with the change in one transaction, never writes an operation twice, and reports it (`applied`);
until then the change is not done. A widget request names its device or phone by the gateway's
reference, so a different device given the same name later is never changed. A message that
interrupts a running reply voids the conversation's unclaimed requests and the turns they answer.
"""

import argparse
import hashlib
import hmac
import json
import os
import re
import secrets
import sys
import time
import unicodedata
from datetime import datetime
from pathlib import Path

from goodmorning.runtime_files import atomic_text, runtime_lock, secretary_path
from goodmorning.web import color_schemes
from goodmorning.web.avatar_images import MAX_AVATAR_BYTES, VARIANTS, save_image
from goodmorning.web.briefing_chat import AVATAR_IDS, write_avatar
from goodmorning.web.location import write_location

FILE = "website-settings-requests.json"
KEEP_SECONDS = (
    7 * 86400
)  # Longer than any retry, so a repeated key is always recognized.
CLAIM_SECONDS = (
    10 * 60
)  # Past this, a page no longer applies a request; the card says to ask again.
LABEL = re.compile(r"[^\x00-\x1f\x7f]{1,80}")
NOTIFY_SWITCHES = ("briefing", "waiting", "chat", "events", "gm", "gn")
NOTIFY_TIMES = ("gm_time", "gn_time")
LEADS = (5, 10, 15, 30, 60)
POP_UPS = (
    "appearance",
    "notifications",
    "phones",
    "account",
    "password",
    "avatar",
    "location",
    "download",
)
# Saved directly in the account's runtime; applies everywhere at once (web, local viewer, widget).
ACCOUNT = ("avatar", "avatar_upload", "location")
# Legacy account-wide settings kept recognized when rendering historical transcripts.
LEGACY_ACCOUNT = ("timezone",)
# Applied only when the user taps the card's button.
TAP = ("link_phone", "unlink_phone", "sign_out")
# Stored by the gateway, which applies them for a turn sent from the chat widget, each only on the
# user's tap of the phone's own confirm button.
WIDGET = ("language", "device_notifications_off", "unlink_phone")


def encode(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"))


def label(value):
    if not isinstance(value, str) or not LABEL.fullmatch(value.strip()):
        raise ValueError(
            "invalid_value: name the phone or device as the user said it or the pop-up lists it"
        )
    return " ".join(value.split())


def notifications(value):
    if (
        not isinstance(value, dict)
        or not value
        or set(value) - {*NOTIFY_SWITCHES, *NOTIFY_TIMES, "lead"}
    ):
        raise ValueError(
            "invalid_value: send only the notification choices that change: "
            + ", ".join((*NOTIFY_SWITCHES, *NOTIFY_TIMES, "lead"))
        )
    for name, item in value.items():
        if name in NOTIFY_SWITCHES and not isinstance(item, bool):
            raise ValueError(f"invalid_value: {name} is true or false")
        if name in NOTIFY_TIMES and not (
            isinstance(item, str) and re.fullmatch(r"(?:[01]\d|2[0-3]):[0-5]\d", item)
        ):
            raise ValueError(f'invalid_value: {name} is a 24-hour time such as "07:30"')
        if name == "lead" and (isinstance(item, bool) or item not in LEADS):
            raise ValueError(
                "invalid_value: lead is one of "
                + ", ".join(map(str, LEADS))
                + " minutes"
            )
    return value


def choice(options, message):
    def check(value):
        if isinstance(value, bool) or value not in options:
            raise ValueError(
                "invalid_value: " + message + ": " + ", ".join(map(str, options))
            )
        return value

    return check


def phone_code(value):
    raw = re.sub(r"[\s-]", "", value.upper()) if isinstance(value, str) else ""
    if not re.fullmatch(r"[A-Z0-9]{8}", raw):
        raise ValueError(
            "invalid_value: the code the app shows has 8 letters and digits, such as ABCD-2345"
        )
    return raw[:4] + "-" + raw[4:]


def sign_out(value):
    if value is not True:
        raise ValueError("invalid_value: sign_out takes the value true")
    return value


# What the chat page applies, each with the check its value must pass here first.
PAGE = {
    "language": choice(("en", "zh-CN"), "website language is one of"),
    "style": choice(tuple(color_schemes.OPTIONS["style"]), "style is one of"),
    "day_scheme": choice(
        tuple(color_schemes.OPTIONS["day"]), "day color scheme is one of"
    ),
    "night_scheme": choice(
        tuple(color_schemes.OPTIONS["night"]), "night color scheme is one of"
    ),
    "widget_theme": choice(
        ("clock", "phone", "day", "night"), "widget theme is one of"
    ),
    "notifications": notifications,
    "notifications_here": choice(
        ("off",),
        'only "off": turning notifications on needs the user\'s own tap, so open the pop-up',
    ),
    "device_notifications_off": label,
    "link_phone": phone_code,
    "unlink_phone": label,
    "sign_out": sign_out,
    "open": choice(POP_UPS, "open one of"),
}


def path(runtime):
    target = Path(runtime) / FILE
    if target.is_symlink():
        raise ValueError("unsafe_path: settings requests must belong to this runtime")
    return target


def load(runtime):
    """The stored requests and the next request ID, which only goes up: an old card never meets a new request."""
    target = path(runtime)
    data = (
        json.loads(target.read_text(encoding="utf-8"))
        if target.is_file()
        else {"requests": []}
    )
    requests = data["requests"]
    return {
        "next": data.get("next")
        or max((entry["seq"] for entry in requests), default=0) + 1,
        "requests": requests,
        # Per conversation, when it was last interrupted and the turns that voided: no request may be
        # tied to them any more.
        "void": data.get("void", {}),
    }


def voided(data, chat):
    return data["void"].get(chat, {}).get("turns", [])


def store(runtime, data):
    atomic_text(path(runtime), encode(data) + "\n")


def page_hash(token):
    return hashlib.sha256(token.encode()).hexdigest()


def chat_items(runtime):
    chats = Path(runtime) / "browser-chats" / "chats.json"
    if chats.is_symlink() or not chats.is_file():
        raise ValueError("no_active_turn: settings change only from a website chat")
    return json.loads(chats.read_text(encoding="utf-8"))


def dispatched_turn(runtime, session):
    """The turn this command answers, from the backend's own chat state, or a refusal when unsure.

    The engine does not tell a command which message it answers. So the newest delivered turn counts
    only if the engine has acknowledged it, it did not interrupt a reply still running and it does not
    merge messages from different pages; otherwise another tab could take the change."""
    for item in chat_items(runtime).values():
        if item.get("session") == session:
            turns = [
                turn
                for turn in item.get("turns", [])
                if not turn.get("undelivered") and not turn.get("local")
            ]
            if not turns:
                break
            newest = turns[-1]
            if (
                not newest.get("accepted")
                or newest.get("interrupt")
                or newest.get("mixed")
            ):
                raise ValueError(
                    "ask_again: a newer message arrived while you worked, or it is still being "
                    "delivered, so this change cannot be tied to the right message; nothing changed. "
                    "Tell the user to ask again once this reply ends"
                )
            return item["id"], newest
    raise ValueError("no_active_turn: settings change only from a website chat")


# For a widget turn, the list the gateway sent with it that names each setting's target.
TARGETS = {
    "device_notifications_off": (
        "devices",
        "Devices with notifications",
        "Notifications → Devices with notifications",
    ),
    "unlink_phone": ("phones", "Linked phones", "Phones → Linked phones"),
}


def same_name(text):
    """How a device or phone name is compared, here and in the gateway: ignoring case and spacing."""
    return "".join(unicodedata.normalize("NFKC", text).casefold().split())


def listed(turn, setting, value):
    """From the widget, a device or phone counts only if it is named as the message's own list names
    exactly one; the listed entry, with the gateway's reference to that one device, is kept."""
    key, heading, pop_up = TARGETS[setting]
    entries = (turn.get("targets") or {}).get(key, [])
    names = [entry["name"] for entry in entries]
    matches = [
        entry for entry in entries if same_name(entry["name"]) == same_name(value)
    ]
    if len(matches) != 1:
        raise ValueError(
            f"invalid_value: name exactly one entry of the message's “{heading}” line"
            + (f" ({', '.join(names)})" if names else " (none listed)")
            + f"; if none is the one meant, ask, or tell the user to choose it in {pop_up}"
        )
    return matches[0]


def user_code(turn, value):
    """A link code counts only if the user typed it, whole, in one message or answer field: injected
    text could otherwise link someone else's phone."""
    typed = turn.get("typed", []) if "answer" in turn else [turn.get("text", "")]
    code = re.compile(
        rf"(?<![A-Z0-9]){value[:4]}[\s-]?{value[5:]}(?![A-Z0-9])", re.IGNORECASE
    )
    if not any(isinstance(text, str) and code.search(text) for text in typed):
        raise ValueError(
            "invalid_value: link only a code the user typed in their own message; "
            "ask them to type the code the GoodMorning app shows"
        )


def change(runtime, session, key, request):
    if (
        not isinstance(request, dict)
        or set(request) - {"setting", "value"}
        or not isinstance(request.get("setting"), str)
    ):
        raise ValueError(
            'invalid_input: send {"setting":NAME,"value":VALUE}; see docs/helper-inputs.md'
        )
    setting, value = request["setting"], request.get("value")
    if setting == "password":
        raise ValueError(
            "password_self_service: never change a password; guide the user to Account → Change password, "
            'optionally with {"setting":"open","value":"password"}'
        )
    if setting not in (*ACCOUNT, *PAGE):
        raise ValueError("unknown_setting: one of " + ", ".join((*ACCOUNT, *PAGE)))
    chat, turn = dispatched_turn(runtime, session)
    target = None
    if setting == "location":
        if not isinstance(value, str) or not value.strip():
            raise ValueError(
                "invalid_value: location must be a city name such as 'London, GB', 'Tokyo, JP', or 'Hangzhou, Zhejiang, CN'"
            )
        value = value.strip()
    elif setting in PAGE:
        value = PAGE[setting](value)
        if turn.get("source") == "widget" and setting not in WIDGET:
            raise ValueError(
                "widget_source: the phone's chat widget has no page to change this on; "
                "tell the user to ask from the website or the app's chat page, naming the pop-up"
            )
        if setting == "link_phone":
            user_code(turn, value)
        if turn.get("source") == "widget" and setting in TARGETS:
            target = listed(turn, setting, value)
            value = target["name"]
    with runtime_lock(runtime, ".website-settings.lock", wait=2):
        now = time.time()
        data = load(runtime)
        # Checked under the lock invalidate takes: an interrupt may void this turn after it was read.
        if turn["id"] in voided(data, chat):
            raise ValueError(
                "ask_again: a newer message arrived while you worked, so this change cannot be tied "
                "to the right message; nothing changed. Tell the user to ask again once this reply ends"
            )
        requests = [
            entry
            for entry in data["requests"]
            if now - entry.get("created", now) < KEEP_SECONDS
        ]
        data["requests"] = requests
        # A retried command never applies twice; a reused key for another change changes nothing.
        old = next(
            (
                entry
                for entry in requests
                if entry["session"] == session and entry["key"] == key
            ),
            None,
        )
        if old:
            if (old["setting"], old["request"]) != (setting, value):
                raise ValueError(
                    "request_key_reused: use a new request key for a different change"
                )
            return receipt(old, repeated=True)
        stored = value
        if setting == "avatar":
            write_avatar(
                runtime, choice((*AVATAR_IDS, "custom"), "avatar is one of")(value)
            )
        elif setting == "avatar_upload":
            stored = avatar_upload(runtime, turn, value)
        elif setting == "location":
            try:
                saved = write_location(runtime, value)
                stored = {
                    "city": saved["city"],
                    "region": saved["region"],
                    "timezone": saved["timezone"],
                }
            except ValueError as error:
                message = str(error)
                if "Initialize" in message:
                    raise ValueError(
                        "profile_uninitialized: finish setup before changing your location"
                    ) from None
                if message.startswith(("location_not_found:", "ambiguous_location:")):
                    raise ValueError(message) from None
                raise ValueError(f"invalid_value: {message}") from None
            except Exception as error:
                raise ValueError(f"location_unavailable: {error}") from None
        entry = {
            "seq": data["next"],
            "at": datetime.now().astimezone().isoformat(),
            "created": now,
            "session": session,
            "key": key,
            "chat": chat,
            "turn": turn["id"],
            "page": turn.get("page"),
            "source": turn.get("source"),
            "setting": setting,
            "request": value,
            "value": stored,
        } | ({"target": target["ref"]} if target else {})
        store(
            runtime, data | {"next": data["next"] + 1, "requests": [*requests, entry]}
        )
        return receipt(entry)


def receipt(entry, repeated=False):
    setting = entry["setting"]
    result = {
        "saved": True,
        "setting": setting,
        "value": entry["value"],
        "id": entry["seq"],
    }
    if repeated:
        result["repeated"] = True
    if setting in (*ACCOUNT, *LEGACY_ACCOUNT):
        return result | {"applies": "account"}
    if entry.get("source") == "widget":
        return result | {
            "applies": "user_tap",
            "next": "Once your reply ends, the chat widget shows a row to tap and then a button that "
            "does this. Ask them to tap it; nothing changes until they do. Do not say it is done.",
        }
    if setting in TAP:
        return result | {
            "applies": "user_tap",
            "next": "A button under your reply does this when the user taps it. "
            "Ask them to tap it; do not say it is done.",
        }
    return result | {
        "applies": "this_page",
        "next": "The page the user wrote from applies this after your reply and "
        "shows the outcome under it. Word it as in progress; do not claim it already changed.",
    }


def avatar_upload(runtime, turn, value):
    if (
        not isinstance(value, dict)
        or set(value) != {"variant", "source"}
        or value["variant"] not in VARIANTS
    ):
        raise ValueError(
            'invalid_value: avatar_upload is {"variant":"day|night|profile","source":PATH}'
        )
    source = Path(value["source"].removeprefix("file://")).resolve()
    # Only an image the user attached to the message being answered becomes the avatar.
    uploads = Path(runtime).resolve() / "browser-uploads"
    attached = {
        (uploads / entry["id"] / "files" / entry["name"]).resolve()
        for entry in turn.get("attachments", [])
    }
    if (
        source not in attached
        or not source.is_file()
        or source.stat().st_size > MAX_AVATAR_BYTES
    ):
        raise ValueError(
            "invalid_value: the source must be a PNG, JPEG or WebP image of at most 5 MB "
            "attached to the message you are answering"
        )
    save_image(runtime, source.read_bytes(), value["variant"])
    write_avatar(runtime, "custom")
    return {"variant": value["variant"]}


def state(entry, now=None):
    """How the chat page may treat a request: open, used (claimed once) or stale. A widget request
    is used only once the gateway's write succeeded; claimed without that it is still applying,
    and failed once the gateway gave up or the claim window passed."""
    late = (now or time.time()) - entry["created"] > CLAIM_SECONDS
    if entry["setting"] in (*ACCOUNT, *LEGACY_ACCOUNT):
        return "saved"
    if entry.get("source") == "widget" and entry.get("claimed"):
        if entry.get("applied"):
            return "used"
        return "failed" if entry.get("failed") or late else "applying"
    if entry.get("claimed"):
        return "used"
    return "stale" if late or entry.get("void") else "open"


def invalidate(runtime, chat, turns):
    """A message that interrupted a running reply: no one can tell which message an earlier request
    answers any more, so the conversation's unclaimed requests are voided and must be asked again,
    and its earlier turns (`turns`, their IDs) can no longer get one: a helper that read one of them
    before this pass is refused when it records."""
    with runtime_lock(runtime, ".website-settings.lock", wait=2):
        data = load(runtime)
        for entry in data["requests"]:
            if (
                entry.get("chat") == chat
                and not entry.get("claimed")
                and not entry.get("void")
            ):
                entry["void"] = time.time()
        # Only the newest turns can still be answered; 200 is the most a conversation holds.
        now = time.time()
        turns = list(dict.fromkeys([*voided(data, chat), *turns]))[-200:]
        data["void"][chat] = {"at": now, "turns": turns}
        # A turn older than any kept request can never get one: its marker has no more to block.
        data["void"] = {
            key: value
            for key, value in data["void"].items()
            if now - value["at"] < KEEP_SECONDS
        }
        store(runtime, data)


def claim(runtime, chat, seq, body, finished):
    """The page's one-time claim of the exact request it shows: returns the change to apply, or why not.

    Only the page that sent the request's turn (its page token) may claim, only after the reply has
    finished, and linking, unlinking or signing out only from the user's tap on its button."""
    if (
        set(body) != {"setting", "page", "tap"}
        or not isinstance(body["setting"], str)
        or not isinstance(body["page"], str)
        or not isinstance(body["tap"], bool)
    ):
        raise ValueError("Invalid settings claim")
    with runtime_lock(runtime, ".website-settings.lock", wait=2):
        data = load(runtime)
        entry = next(
            (
                item
                for item in data["requests"]
                if item["seq"] == seq and item.get("chat") == chat
            ),
            None,
        )
        if (
            entry is None
            or entry["setting"] != body["setting"]
            or entry["setting"] in (*ACCOUNT, *LEGACY_ACCOUNT)
        ):
            raise ValueError("Unknown settings request")
        if not entry.get("page") or not hmac.compare_digest(
            entry["page"], page_hash(body["page"])
        ):
            raise ValueError("Only the page that sent this message can apply it")
        # Every change asked for from the widget waits for the user's tap on the phone.
        tapped = entry["setting"] in TAP or entry.get("source") == "widget"
        if body["tap"] != tapped:
            raise ValueError(
                "This change is applied only by a tap on its button"
                if tapped
                else "Invalid settings claim"
            )
        if not finished:
            return {"claimed": False, "state": "running"}
        stale = not entry.get("claimed") and entry.get("turn") in voided(data, chat)
        current = "stale" if stale else state(entry)
        # A widget request stays claimable while the gateway has not reported it: the claim always
        # returns its one operation, which the gateway records with its write, at most once.
        widget = entry.get("source") == "widget"
        if current not in (("open", "applying") if widget else ("open",)):
            return {"claimed": False, "state": current}
        entry.setdefault("claimed", time.time())
        if widget:
            entry.setdefault("operation", secrets.token_hex(16))
        store(runtime, data)
        return {
            "claimed": True,
            "seq": seq,
            "setting": entry["setting"],
            "value": entry["value"],
        } | (
            {
                "operation": entry["operation"],
                "deadline": entry["created"] + CLAIM_SECONDS,
                "target": entry.get("target"),
            }
            if widget
            else {}
        )


def applied(runtime, chat, seq, body):
    """The gateway's report on a widget request: the outcome it recorded for the claim's operation,
    or, for one never claimed, that it gave up (`operation` null)."""
    if (
        set(body) != {"setting", "page", "ok", "operation"}
        or not isinstance(body["setting"], str)
        or not isinstance(body["page"], str)
        or not isinstance(body["ok"], bool)
        or not isinstance(body["operation"], (str, type(None)))
    ):
        raise ValueError("Invalid settings report")
    with runtime_lock(runtime, ".website-settings.lock", wait=2):
        data = load(runtime)
        entry = next(
            (
                item
                for item in data["requests"]
                if item["seq"] == seq and item.get("chat") == chat
            ),
            None,
        )
        if (
            entry is None
            or entry["setting"] != body["setting"]
            or entry.get("source") != "widget"
            # A claimed request reports its own operation; one it can't apply (its device is gone or
            # now ambiguous) is given up before any claim.
            or entry.get("operation") != body["operation"]
            or body["operation"] is None
            and body["ok"]
            or not entry.get("page")
            or not hmac.compare_digest(entry["page"], page_hash(body["page"]))
        ):
            raise ValueError("Unknown settings request")
        if not entry.get("applied") and not entry.get("failed"):
            entry.setdefault("claimed", time.time())
            entry["applied" if body["ok"] else "failed"] = time.time()
            store(runtime, data)
        return {"state": state(entry)}


def changes(runtime, owners):
    """Receipts for chat history: session-owned and bounded, like the other action receipts."""
    now = time.time()
    return [
        {
            "seq": entry["seq"],
            "at": entry["at"],
            "turn": entry.get("turn"),
            "source": entry.get("source"),
            "target": entry.get("target"),
            "setting": entry["setting"],
            "value": entry["value"],
            "state": state(entry, now),
        }
        for entry in load(runtime)["requests"]
        if entry["session"] in owners
    ][-30:]


def main(argv=None):
    parser = argparse.ArgumentParser(
        description=__doc__,
        epilog="JSON input fields and tested examples: docs/helper-inputs.md",
    )
    parser.add_argument("--secretary-dir")
    parser.add_argument("--session")
    parser.add_argument("--request-key")
    inputs = parser.add_mutually_exclusive_group(required=True)
    inputs.add_argument("--input-stdin", action="store_true")
    inputs.add_argument("--input-json")
    args = parser.parse_args(argv)
    # The engine sets its own session for each command; the model's --session is only a fallback.
    args.session = os.environ.get("OPENCODE_SESSION_ID") or args.session
    try:
        if not args.session or not args.request_key:
            raise ValueError(
                "session_required: pass the native --session and a stable --request-key"
            )
        text = args.input_json if args.input_json is not None else sys.stdin.read(2001)
        if not text or len(text) > 2000:
            raise ValueError(
                "input_required: supply bounded JSON with --input-stdin or --input-json"
            )
        print(
            encode(
                change(
                    secretary_path(args.secretary_dir),
                    args.session,
                    args.request_key,
                    json.loads(text),
                )
            )
        )
        return 0
    except (ValueError, OSError) as error:
        message = (
            f"invalid_input: malformed JSON ({error.msg}); nothing was saved"
            if isinstance(error, json.JSONDecodeError)
            else str(error)
            if isinstance(error, ValueError)
            else "settings_unavailable: preserve storage and inspect the runtime"
        )
        print(encode({"error": message.split(":", 1)[0], "next": message}))
        return 1


if __name__ == "__main__":
    sys.exit(main())
