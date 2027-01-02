"""Private live seven-day viewer and narrowly scoped OpenCode generation bridge."""

import argparse
import gzip
import hashlib
import json
import logging
import re
import secrets
import threading
import time
from contextlib import ExitStack
from datetime import date as Date
from datetime import timedelta
from http.server import BaseHTTPRequestHandler
from http.server import ThreadingHTTPServer as _ThreadingHTTPServer
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import parse_qs, quote, urlencode, urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener

from goodmorning.briefings import briefing_document as native
from goodmorning.briefings.briefing_day import briefing_day
from goodmorning.briefings.briefing_document import source_path
from goodmorning.briefings.briefing_images import (
    checked_image,
    small_preview,
)
from goodmorning.briefings.briefing_stream import load as load_preview
from goodmorning.briefings.briefing_stream import require_final
from goodmorning.briefings.briefing_web import (
    ASSETS,
    KINDS,
    build,
    loader_scene,
)
from goodmorning.runtime_files import atomic_text, profile_fields, runtime_lock

from . import (
    about_me,
    app_briefings,
    ideas,
    rune_app,
    schedule,
    ui_json,
)
from . import color_schemes as site_colors
from . import language as ui
from . import location as site_location
from . import models as site_models
from .activity import ACTIVITY_PATH
from .activity import snapshot as activity_snapshot
from .avatar_images import (
    AVATAR_UPLOAD_ROUTE,
    MAX_AVATAR_BYTES,
    find_image,
    image_urls,
    save_image,
)
from .bridge_json import read_json
from .briefing_chat import (
    AVATAR_FILES,
    DELIVERY_GRACE,
    DROPPED_BODY_BYTES,
    Chats,
    avatar_id,
    close_question,
    model_answer,
    parked_forms,
    read_avatar,
    valid_answer,
    write_avatar,
)
from .briefing_reminders import ReminderLines, Unknown
from .briefing_resources import (
    ByteCache,
    Resources,
    accepts_gzip,
)
from .chat_theme import clock_theme
from .chat_uploads import (
    IMAGE_ROUTE,
    MAX_UPLOAD_BYTES,
    UPLOAD_ROUTE,
    expire_forever,
    upload_name,
)
from .generation_clock import timestamp
from .quick_notes import Notes
from .release import acknowledge_version, release_info
from .session_inventory import job_session_title

DROPPED_ROUTE = re.compile(r"/api/chats/([a-f0-9]{32})/dropped")
ENGINE_UNREADY_CODES = ("service_starting", "service_stopping", "service_failed")


def _log_dispatch_failure(phase, error):
    """Log safe failure metadata without prompt text or raw exception messages."""
    if isinstance(error, HTTPError):
        logging.getLogger(__name__).warning(
            "briefing_dispatch_failed phase=%s error=%s status=%s",
            phase,
            type(error).__name__,
            error.code,
        )
        try:
            error.close()
        except Exception:  # noqa: BLE001
            pass
    else:
        logging.getLogger(__name__).warning(
            "briefing_dispatch_failed phase=%s error=%s",
            phase,
            type(error).__name__,
        )


def is_engine_unready_error(error):
    """True when the engine lifecycle gate returned HTTP 503 before accepting the request."""
    if not isinstance(error, HTTPError) or error.code != 503:
        return False
    try:
        raw = error.read(4096)
    except Exception:  # noqa: BLE001
        return False
    finally:
        try:
            error.close()
        except Exception:  # noqa: BLE001
            pass
    if not raw:
        return False
    try:
        payload = json.loads(raw)
    except (ValueError, TypeError, UnicodeError):
        return False
    return isinstance(payload, dict) and payload.get("code") in ENGINE_UNREADY_CODES


# Waiting-page labels for the step the job helper recorded: collecting a section's
# sources, then writing it with (one, many, none-or-unknown) item counts.
COLLECTING = {
    "weather": "Checking the weather forecast",
    "news": "Collecting the news",
    "schedule": "Looking through your calendar",
    "tasks": "Gathering your tasks",
    "attention": "Checking your reminders",
    "today": "Looking over today’s updates",
    "anime": "Checking for new episodes",
    "games": "Checking game sales",
    "stocks": "Checking your stocks",
    "letter": "Looking back on your week",
}
WRITING = {
    "weather": ("Writing up the weather",) * 3,
    "news": (
        "Choosing from 1 story",
        "Choosing from {count} stories",
        "Writing up the news",
    ),
    "schedule": (
        "Arranging 1 appointment",
        "Arranging {count} appointments",
        "Writing up your schedule",
    ),
    "tasks": ("Sorting 1 task", "Sorting {count} tasks", "Writing up your tasks"),
    "attention": (
        "Writing up 1 reminder",
        "Writing up {count} reminders",
        "Writing up your reminders",
    ),
    "today": (
        "Reviewing 1 update from today",
        "Reviewing {count} updates from today",
        "Reviewing your day",
    ),
    "anime": (
        "Writing up 1 new episode",
        "Writing up {count} new episodes",
        "Writing up new episodes",
    ),
    "games": (
        "Writing up 1 game deal",
        "Writing up {count} game deals",
        "Writing up game sales",
    ),
    "stocks": (
        "Summing up 1 holding",
        "Summing up {count} holdings",
        "Summing up your stocks",
    ),
    "letter": ("Writing your weekly letter",) * 3,
}


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *_):
        return None


class Chamber:
    def __init__(self, url, directory):
        parsed = urlsplit(url)
        if (
            parsed.scheme != "http"
            or parsed.hostname != "127.0.0.1"
            or parsed.path not in ("", "/")
            or parsed.username
            or parsed.query
            or parsed.fragment
        ):
            raise ValueError("The engine must be an explicit loopback HTTP origin")
        self.url, self.directory = url.rstrip("/"), str(directory)

    def request(self, path, body=None, method=None, *, timeout=20):
        headers = {"x-opencode-directory": quote(self.directory, safe="")}
        if body is not None:
            headers["Content-Type"] = "application/json"
        request = Request(
            self.url + path,
            data=json.dumps(body).encode() if body is not None else None,
            headers=headers,
            method=method,
        )
        with build_opener(NoRedirect).open(request, timeout=timeout) as response:
            return read_json(
                response,
                attachment_data=urlsplit(path).path.endswith(("/prompt", "/message")),
                message_data=urlsplit(path).path.endswith("/message"),
            )

    def status(self, session, *, timeout=None):
        """Native `/api/session/active` lists only running sessions, parked questions included."""
        active = (
            self.request("/api/session/active", timeout=timeout)
            if timeout is not None
            else self.request("/api/session/active")
        )
        return {
            "sessionStatus": {"type": "busy" if session in active["data"] else "idle"}
        }

    def control(self, action, **parameters):
        """The four session actions GoodMorning uses, on OpenCode's native API.

        Each returns the small shape its callers read."""
        if action == "session.create":
            title = parameters.get("title")
            created = self.request(
                "/api/session",
                {
                    "location": {"directory": self.directory},
                    **({"title": title} if title else {}),
                },
            )
            return {"sessionId": created["data"]["id"]}
        if action == "session.send":
            # A session keeps the model and agent last set on it.
            sent = self.request(
                f"/api/session/{parameters['sessionId']}/prompt",
                {"text": parameters["prompt"]},
            )
            receipt = sent.get("data", {})
            return {
                "promptDispatched": isinstance(receipt.get("id"), str)
                and bool(receipt["id"])
            }
        if action == "session.status":
            return self.status(
                parameters["sessionId"], timeout=parameters.get("timeout")
            )
        if action != "session.messages":
            raise ValueError("Unsupported engine action")
        session = parameters["sessionId"]
        limit = parameters.get("limit", 100)
        messages, cursor = [], None
        for _ in range(max(10, limit // 10)):
            query = {
                "limit": 200,
                **({"cursor": cursor} if cursor else {"order": "desc"}),
            }
            page = self.request(f"/api/session/{session}/message?" + urlencode(query))
            for entry in page["data"]:
                role = entry.get("type")
                if role not in ("user", "assistant"):
                    continue
                text = (
                    entry.get("text", "")
                    if role == "user"
                    else "".join(
                        part["text"]
                        for part in entry.get("content", [])
                        if part.get("type") == "text"
                    )
                )
                # The engine interrupts a run after an hour without activity, closing a question
                # nobody answered. Its input is private tool state, so only the tool IDs remain.
                questions = [
                    part["id"]
                    for part in entry.get("content", [])
                    if role == "assistant"
                    and part.get("type") == "tool"
                    and part.get("name") == "question"
                ]
                if questions and (entry.get("error") or {}).get("type") == "aborted":
                    messages.append(
                        {
                            "id": entry["id"] + ":expired",
                            "role": "assistant",
                            "text": "",
                            "kind": "expired",
                            "tools": questions,
                        }
                    )
                if text.strip():
                    messages.append(
                        {"id": entry["id"], "role": role, "text": text.strip()}
                    )
            next_cursor = page["cursor"].get("next")
            if len(messages) >= limit or not next_cursor:
                break
            if next_cursor == cursor:
                raise ValueError("Repeated message cursor")
            cursor = next_cursor
        return {
            **self.status(session),
            "messages": list(reversed(messages[:limit])),
            "more": len(messages) > limit or bool(next_cursor),
        }

    def relocate(self, session):
        """A session keeps its original release location across server updates. Moves only this
        resumed session to the running release, without replacing its history; True when it moved."""
        if (
            self.request(f"/api/session/{session}")["data"]["location"]["directory"]
            == self.directory
        ):
            return False
        self.request(f"/api/session/{session}/move", {"directory": self.directory})
        if (
            self.request(f"/api/session/{session}")["data"]["location"]["directory"]
            != self.directory
        ):
            raise ValueError("Conversation release update was not confirmed")
        return True

    def pending(self, session, *, timeout=None):
        try:
            if timeout is not None:
                return (
                    self.request(f"/api/session/{session}/form", timeout=timeout).get(
                        "data", []
                    ),
                    self.request(
                        f"/api/session/{session}/permission", timeout=timeout
                    ).get("data", []),
                )
            return (
                self.request(f"/api/session/{session}/form").get("data", []),
                self.request(f"/api/session/{session}/permission").get("data", []),
            )
        except HTTPError as error:
            # A session from a pruned release has no loadable instance, so no question can be waiting.
            if error.code != 404:
                raise
            return [], []


class BrowserApp:
    def __init__(self, runtime, chamber=None, now=None, *, preflight=False):
        self.runtime = runtime.resolve()
        self.chamber, self.now = chamber, now
        self.preflight = preflight
        self.csrf = secrets.token_urlsafe(32)
        self.lock = threading.RLock()
        self.cache = ByteCache(16 * 1024 * 1024, 14)
        self.profile_cache = None
        self.media = ByteCache(4 * 1024 * 1024, 128)
        self.thumbnails = ByteCache(2 * 1024 * 1024, 128)
        self.resources = Resources(ASSETS)
        self.chats = Chats(self.runtime, chamber)
        self.reminders = ReminderLines(self.runtime, chamber)
        self.notes = Notes(self.runtime)
        self.job_dir = self.runtime / "browser-jobs"
        if self.job_dir.is_symlink():
            raise ValueError("Unsafe job directory")
        self.job_dir.mkdir(mode=0o700, exist_ok=True)
        self.job_file = self.job_dir / "jobs.json"
        if self.job_file.is_symlink():
            raise ValueError("Unsafe job registry")
        self.jobs = (
            json.loads(self.job_file.read_text()) if self.job_file.exists() else {}
        )
        # Jobs whose preflight runs in a background thread; nothing is sent yet.
        self.preparing = set()
        # (date.kind) keys with an in-flight recover() or regenerate() across unlocked work.
        self.transitioning = set()
        from goodmorning.briefings.briefing_job import context_path
        from goodmorning.briefings.briefing_stream import bounded_json

        # A restart cannot prove that an interrupted create/send failed.
        for job in self.jobs.values():
            if job["state"] == "starting":
                job["state"] = "uncertain"
                job["uncertain_since"] = time.time()
            elif job["state"] == "preflight" and not job.get("session"):
                # Only a saved question survives a restart. Anything else was
                # interrupted before dispatch, sent nothing and can be restarted.
                target = context_path(self.runtime, job["id"])
                try:
                    awaiting = target.exists() and bounded_json(target, 300_000).get(
                        "awaiting"
                    )
                except (OSError, ValueError, AttributeError):
                    # An unreadable context stops only its own job; the file is kept.
                    awaiting = False
                if not awaiting:
                    job["state"] = "stopped"
        if self.jobs:
            self.save_jobs()

    def profile(self):
        path = self.runtime / "profile.md"
        signature = self.file_signature(path)
        with self.lock:
            if self.profile_cache is None or self.profile_cache[0] != signature:
                self.profile_cache = signature, profile_fields(self.runtime)
            return self.profile_cache[1]

    @staticmethod
    def file_signature(path):
        if path.is_symlink():
            raise ValueError("Unsafe cached source")
        try:
            stat = path.stat()
            return stat.st_ino, stat.st_mtime_ns, stat.st_ctime_ns, stat.st_size
        except FileNotFoundError:
            return None

    @property
    def zone(self):
        return self.profile().get("timezone")

    def today(self):
        zone = self.zone
        if not zone:
            raise ValueError("Initialize your profile timezone first")
        return briefing_day(zone, self.now() if self.now else None)

    def location_settings(self):
        initialized, current = site_location.read_location(
            self.runtime, self.now() if self.now else None
        )
        if not initialized:
            return {
                "initialized": False,
                "city": None,
                "region": None,
                "timezone": None,
            }
        return {"initialized": True, **current}

    def search_locations(self, query):
        now = self.now() if self.now else None
        return {"results": site_location.search_locations(query, now=now)}

    def set_location(self, payload):
        now = self.now() if self.now else None
        with self.lock:
            saved = site_location.write_location(self.runtime, payload, now=now)
            self.profile_cache = None
        return {
            **saved,
            "date": briefing_day(saved["timezone"], now),
            **clock_theme(saved["timezone"], now),
        }

    def avatar(self):
        return read_avatar(self.runtime)

    def release_seen(self, replacement=None):
        with self.lock:
            path = self.runtime / "release-seen.json"
            self.file_signature(path)
            seen = json.loads(path.read_text())["version"] if path.exists() else None
            if replacement is not None:
                seen = acknowledge_version(replacement, seen)
                atomic_text(path, json.dumps({"version": seen}) + "\n")
            return seen

    def set_avatar(self, value):
        with self.lock:
            return write_avatar(self.runtime, avatar_id(value))

    def avatar_sources(self):
        sources = {
            entry: {
                variant: self.resources.urls.get(name, "/" + name)
                for variant, name in files.items()
            }
            for entry, files in AVATAR_FILES.items()
        }
        custom = image_urls(self.runtime)
        if custom:
            sources["custom"] = custom
        return sources

    def app_profile(self):
        """The secretary's name and portrait for the Android widgets."""
        from goodmorning.runtime_files import normalize_secretary_name

        name = (
            normalize_secretary_name(
                profile_fields(self.runtime).get("secretary_name", "")
            )
            or None
        )
        avatar = self.avatar()
        urls = image_urls(self.runtime) if avatar == "custom" else None
        return {
            "name": name,
            "avatar": avatar,
            "image": urls and (urls["profile"] or urls["day"]),
        }

    def reminder_state(self):
        """Today's editions as reminders see them, and the lines to remind with in the website language."""
        date = self.today()
        editions = {}
        for kind in KINDS:
            job = self.jobs.get(date + "." + kind)
            state = self.status(job["id"])["state"] if job else "missing"
            saved = self.source(date, kind).is_file() and (
                state in ("ready", "missing") or not self.preflight
            )
            editions[kind] = (
                "ready"
                if saved
                else "missing"
                if state in ("ready", "missing")
                else state
            )
        return {
            "date": date,
            "timezone": self.zone,
            "editions": editions,
            **self.reminders.current(ui.current()),
        }

    def chat_state(self, chat):
        """A sort conversation's state; one still waiting in the gateway's line is not here yet."""
        try:
            return self.chats.status(chat, include_messages=False)["state"]
        except ValueError:
            return "starting"

    def avatar_settings(self):
        with self.lock:
            return {
                "avatar": self.avatar(),
                "avatars": [
                    {"id": entry, **source}
                    for entry, source in self.avatar_sources().items()
                ],
            }

    def upload_avatar(self, data, variant="night"):
        with self.lock:
            self.file_signature(self.runtime / "website-avatar.json")
            save_image(self.runtime, data, variant)
            self.set_avatar("custom")
            return self.avatar_settings()

    def chat_settings(self):
        from goodmorning.setup_check import profile_status

        try:
            status = profile_status(self.runtime, self.profile(), ui.current())
            ready = status["profile_ready"]
            secretary_name = status.get("secretary_name")
        except (ValueError, KeyError):
            ready = False
            secretary_name = None
        current = self.avatar()
        return {
            "defaultMode": "secretary" if ready else "initialize",
            "connected": bool(self.chamber),
            **clock_theme(
                self.profile().get("timezone"), self.now() if self.now else None
            ),
            "secretary_name": secretary_name,
            "avatar": current,
            "avatars": self.avatar_settings()["avatars"],
        }

    def dates(self):
        today = Date.fromisoformat(self.today())
        return [(today - timedelta(days=i)).isoformat() for i in range(7)]

    def source(self, date, kind):
        if date not in self.dates() or kind not in KINDS:
            raise ValueError("Edition outside the seven-day window")
        return source_path(self.runtime, date, kind)

    def save_jobs(self):
        atomic_text(self.job_file, json.dumps(self.jobs) + "\n")

    def files(self, date, kind):
        signature = []
        source = self.source(date, kind)
        if source.is_symlink():
            raise ValueError("Unsafe source")
        signature.append(self.file_signature(source))
        signature = (str(source), *signature)
        manifest = self.runtime / "browser-images" / date / "manifest.json"
        if manifest.is_symlink() or manifest.parent.is_symlink():
            raise ValueError("Unsafe image manifest")
        signature += (self.file_signature(manifest),)
        with self.lock:
            key = date, kind, ui.current()
            cached = self.cache.get(key)
            if not cached or cached[0] != signature:
                files = (
                    build(self.runtime, date, include_assets=False, kind=kind)
                    if signature[1]
                    else {}
                )
                for name, data in files.items():
                    if name.startswith("media/"):
                        shared = self.media.get(name)
                        if shared is None:
                            self.media.put(name, data, len(data))
                        else:
                            files[name] = shared
                # Each immutable byte string is counted once, including index aliases.
                size = sum(
                    len(data)
                    for data in {id(data): data for data in files.values()}.values()
                )
                self.cache.put(key, (signature, files), size)
                return files
            return cached[1]

    def image(self, name):
        # The caller's route permits only a SHA-256-named WebP, never a path.
        with self.lock:
            cached = self.media.get("media/" + name)
            if cached is not None:
                return cached
            root = self.runtime / "browser-images"
            if root.is_symlink():
                return None
            for directory in [root / "objects"] + [root / day for day in self.dates()]:
                data = checked_image(directory / name, name[:64])
                if data is not None:
                    self.media.put("media/" + name, data, len(data))
                    return data
        return None

    def thumbnail(self, name):
        with self.lock:
            cached = self.thumbnails.get(name)
            if cached is not None:
                return cached
            data = self.image(name)
            if data is None:
                return None
            try:
                preview = small_preview(data)
            except (ImportError, ValueError, OSError):
                return None
            self.thumbnails.put(name, preview, len(preview))
            return preview

    def start(self, date, kind, requested_at=None):
        if self.chat_settings()["defaultMode"] == "initialize":
            raise ValueError("Initialize your secretary before preparing a briefing")
        self.source(date, kind)
        if date != self.today() or not self.chamber:
            raise ValueError("Only today can be generated with a connected secretary")
        with self.lock:
            if self.source(date, kind).exists():
                existing = self.jobs.get(date + "." + kind)
                if (
                    existing
                    and self.preflight
                    and self.status(existing["id"])["state"] != "ready"
                ):
                    return {
                        "job": existing["id"]
                    }  # A snapshot without its owning final marker is not ready.
                return {"ready": True}
            key = date + "." + kind
            if key in self.jobs:
                return {"job": self.jobs[key]["id"]}
            job = {
                "id": secrets.token_hex(16),
                "date": date,
                "kind": kind,
                "state": "starting",
                "language": ui.current(),
                "model": site_models.current(),
                "created": time.time(),
            }
            started = (
                requested_at
                if requested_at is not None
                else (self.now().timestamp() if self.now else time.time())
            )
            job["generation_started_at"] = timestamp(started)
            if self.preflight:
                job.update(state="preflight")
            else:
                self._begin_starting(job)
            self.jobs[key] = job
            self.save_jobs()  # Record intent before any upstream side effect.
            if self.preflight:
                self.preparing.add(job["id"])
            # Preflight reads calendars and records, which can take seconds; the
            # receipt returns at once so the page shows progress while it runs (#370).
            threading.Thread(
                target=self.prepare_and_dispatch if self.preflight else self.dispatch,
                args=(job,),
                daemon=True,
            ).start()
            return {"job": job["id"]}

    def prepare_and_dispatch(self, job):
        from goodmorning.briefings.briefing_preflight import initialize

        try:
            context = initialize(self.runtime, job)
        except Exception as error:  # noqa: BLE001
            context = None
            logging.getLogger(__name__).warning(
                "briefing_preflight_failed (%s)", type(error).__name__
            )
        with self.lock:
            self.preparing.discard(job["id"])
            # A failed preflight stops before dispatch, so the gateway releases
            # the slot and the user can restart it.
            # Decided under the lock: a feedback reply may set `starting` and
            # dispatch on its own as soon as the lock is released.
            dispatch = context is not None and not context["awaiting"]
            if context is None:
                job["state"] = "stopped"
            elif dispatch:
                self._begin_starting(job)
            # A job waiting for an answer keeps its saved `preflight` state.
            if context is None or dispatch:
                try:
                    self.save_jobs()
                except OSError as error:
                    # Never dispatch what the registry can't record; stop so the user can restart it.
                    logging.getLogger(__name__).warning(
                        "briefing_registry_write_failed (%s)", type(error).__name__
                    )
                    job["state"], dispatch = "stopped", False
        if dispatch:
            self.dispatch(job)

    def generation_prompt(self, job):
        selected = job.get("language", "en")
        job_label, runtime_label = (
            ("浏览器任务", "运行目录")
            if selected == "zh-CN"
            else ("Browser job", "Runtime")
        )
        edition = (
            f"请准备我的{'早间' if job['kind'] == 'gm' else '晚间'}简报（/{job['kind']}）。"
            if selected == "zh-CN"
            else f"/{job['kind']}"
        )
        return (
            f"{edition}\n{job_label}: {job['id']}\n"
            f"{runtime_label}: {self.runtime}\nWebsite language: {selected}"
        )

    def prepared_prompt(self, job):
        """The request with this job's `prepare` receipt, run here so the model starts on its first step."""
        prompt = self.generation_prompt(job)
        if not self.preflight:
            return (
                prompt  # Without preflight there is no saved context to prepare from.
            )
        from goodmorning.briefings.briefing_job import act

        receipt = act(self.runtime, job["id"], job["session"], "prepare")
        label = "准备回执" if job.get("language") == "zh-CN" else "Prepare receipt"
        return f"{prompt}\n{label}: {json.dumps(receipt, ensure_ascii=False, separators=(',', ':'))}"

    @staticmethod
    def _begin_starting(job, *, question=None):
        """Record pre-send intent atomically before launching a background send."""
        job["state"] = "starting"
        job["pending_send"] = False
        job["dispatch_nonce"] = secrets.token_hex(8)
        job.pop("prompt_hash", None)
        job.pop("prompt_needed", None)
        job.pop("uncertain_since", None)
        if question is not None:
            job["uncertain_question"] = question["id"]
        else:
            job.pop("uncertain_question", None)

    @staticmethod
    def _clear_dispatch_tracking(job):
        for field in (
            "pending_send",
            "dispatch_nonce",
            "prompt_hash",
            "prompt_needed",
            "uncertain_since",
            "uncertain_question",
        ):
            job.pop(field, None)

    def dispatch(self, job):
        try:
            result = self.chamber.control(
                "session.create",
                title=job_session_title(
                    ui.text(
                        KINDS[job["kind"]] + " briefing", lang=job.get("language", "en")
                    ),
                    job["date"],
                ),
            )
            session = result["sessionId"]
            if not re.fullmatch(r"ses[A-Za-z0-9_]+", session):
                raise ValueError("Invalid session")
            with self.lock:
                job["session"] = session
                self.save_jobs()
        except Exception as error:  # noqa: BLE001
            _log_dispatch_failure("session.create", error)
            with self.lock:
                job["state"] = "stopped"
                self._clear_dispatch_tracking(job)
                self.save_jobs()
            return
        try:
            site_models.apply_to_session(
                self.chamber, session, job.get("model", site_models.DEFAULT)
            )
        except Exception as error:  # noqa: BLE001
            _log_dispatch_failure("apply_to_session", error)
            with self.lock:
                job["state"] = "stopped"
                self._clear_dispatch_tracking(job)
                self.save_jobs()
            return
        try:
            prompt = self.prepared_prompt(job)
        except Exception as error:  # noqa: BLE001
            # Nothing was sent: stop with a definite state instead of a model run without its receipt.
            logging.getLogger(__name__).warning(
                "briefing_prepare_failed (%s)", type(error).__name__
            )
            with self.lock:
                job["state"] = "stopped"
                self._clear_dispatch_tracking(job)
                self.save_jobs()
            return
        prompt_hash = hashlib.sha256(prompt.strip().encode()).hexdigest()
        with self.lock:
            job["prompt_hash"] = prompt_hash
            job["prompt_needed"] = (
                job.get("delivered_hashes", []).count(prompt_hash) + 1
            )
            job["pending_send"] = True
            job.setdefault("dispatch_nonce", secrets.token_hex(8))
            job.pop("uncertain_question", None)
            self.save_jobs()
        try:
            dispatched = self.chamber.control(
                "session.send", sessionId=session, prompt=prompt
            )
            if dispatched.get("promptDispatched") is not True:
                raise ValueError("Prompt dispatch was not confirmed")
        except Exception as error:  # noqa: BLE001
            unready = is_engine_unready_error(error)
            _log_dispatch_failure("session.send", error)
            with self.lock:
                if unready:
                    job["state"] = "stopped"
                    self._clear_dispatch_tracking(job)
                else:
                    job["state"] = "uncertain"
                    job["uncertain_since"] = time.time()
                self.save_jobs()  # Never blindly replay a possibly dispatched request.
            return
        with self.lock:
            job.update(state="running", running_at=time.time())
            job.setdefault("delivered_hashes", []).append(prompt_hash)
            self._clear_dispatch_tracking(job)
            self.save_jobs()

    def regenerate(self, body):
        """Replace only an explicitly confirmed, quiescent edition; never erase its records."""
        if (
            not isinstance(body, dict)
            or set(body) != {"date", "kind", "id", "previous"}
            or not isinstance(body["id"], str)
            or not re.fullmatch("[a-f0-9]{32}", body["id"])
        ):
            raise ValueError("Invalid regeneration request")
        date, kind = body["date"], body["kind"]
        self.source(date, kind)
        if not self.preflight or not self.chamber or date != self.today():
            raise ValueError(
                "Only today’s briefing can be regenerated, and only while your secretary is connected."
            )
        if self.chat_settings()["defaultMode"] == "initialize":
            raise ValueError("Initialize your secretary before preparing a briefing")
        from goodmorning.briefings.briefing_job import context_path
        from goodmorning.briefings.briefing_preflight import (
            answer,
            has_committed_feedback,
            initialize,
        )
        from goodmorning.briefings.briefing_replacement import snapshot
        from goodmorning.briefings.briefing_stream import bounded_json

        key = date + "." + kind
        with self.lock:
            previous = self.jobs.get(key)
            if previous and previous.get("regeneration_request") == body["id"]:
                return {"job": previous["id"]}
            if body["previous"] != (previous["id"] if previous else None):
                raise ValueError("This briefing changed; refresh before regenerating")
            if key in self.transitioning or (
                previous
                and (
                    previous["state"] in ("starting", "uncertain")
                    or previous["id"] in self.preparing
                )
            ):
                raise ValueError(
                    "A request may still be running. Ask your administrator to check it before regenerating."
                )
            self.transitioning.add(key)
            prev_copy = dict(previous) if previous else None
            language = ui.current()
            model = site_models.current()

        try:
            with ExitStack() as locks:
                baseline, raw = snapshot(self.runtime, date, kind)
                if not prev_copy and raw is None and not baseline["run"]["ran"]:
                    raise ValueError("Prepare a briefing before regenerating it")
                if prev_copy:
                    locks.enter_context(
                        runtime_lock(self.job_dir, prev_copy["id"] + ".workflow.lock")
                    )
                    locks.enter_context(
                        runtime_lock(self.job_dir, prev_copy["id"] + ".preview.lock")
                    )
                session = (
                    prev_copy.get("session")
                    if prev_copy
                    else baseline["run"]["session"]
                )
                if session:
                    forms, permissions = self.chamber.pending(session)
                    # A complete job's session may still be tidying memory and replying; a replacement writes no memory, so it need not wait.
                    busy = (
                        not (prev_copy and prev_copy["state"] == "complete")
                        and self.chamber.control("session.status", sessionId=session)[
                            "sessionStatus"
                        ]["type"]
                        != "idle"
                    )
                    if forms or permissions or busy:
                        raise ValueError(
                            "Finish or stop the existing session and resolve pending inputs before regenerating"
                        )
                context = None
                if prev_copy:
                    target = context_path(self.runtime, prev_copy["id"])
                    context = bounded_json(target, 300_000) if target.exists() else None
                    if (
                        context
                        and context.get("awaiting")
                        and context.get("browser_answer") is not None
                        and has_committed_feedback(self.runtime, prev_copy, context)
                    ):
                        context = answer(
                            self.runtime, prev_copy, context["browser_answer"]
                        )
                locks.enter_context(runtime_lock(self.runtime, ".state.lock"))
                baseline, raw = snapshot(self.runtime, date, kind)
                job = {
                    "id": secrets.token_hex(16),
                    "date": date,
                    "kind": kind,
                    "state": "preflight",
                    "language": language,
                    "model": model,
                    "created": time.time(),
                    "replacement": baseline,
                    "regeneration_request": body["id"],
                }
                # Replacing presentation must not change a reminder's original trigger.
                job["generation_started_at"] = (
                    prev_copy.get("generation_started_at") if prev_copy else None
                )
                try:
                    context = initialize(self.runtime, job, previous=context)
                except Exception as error:  # noqa: BLE001
                    logging.getLogger(__name__).warning(
                        "briefing_regeneration_preflight_failed (%s)",
                        type(error).__name__,
                    )
                    # No replacement owner or model dispatch has been committed.
                    raise ValueError(
                        "Regeneration stopped before the new briefing was saved. Your previous briefing is preserved."
                    ) from None
                with self.lock:
                    current = self.jobs.get(key)
                    if current and current.get("regeneration_request") == body["id"]:
                        return {"job": current["id"]}
                    if body["previous"] != (current["id"] if current else None):
                        raise ValueError(
                            "This briefing changed; refresh before regenerating"
                        )
                    if current and (
                        current["state"] in ("starting", "uncertain")
                        or current["id"] in self.preparing
                    ):
                        raise ValueError(
                            "A request may still be running. Ask your administrator to check it before regenerating."
                        )
                    if (
                        current
                        and prev_copy
                        and (
                            current["state"] != prev_copy["state"]
                            or current.get("session") != prev_copy.get("session")
                            or current.get("preflight_revision", 0)
                            != prev_copy.get("preflight_revision", 0)
                            or current.get("recovery_request")
                            != prev_copy.get("recovery_request")
                        )
                    ):
                        raise ValueError(
                            "This briefing changed; refresh before regenerating"
                        )
                    if raw is not None:
                        atomic_text(
                            self.job_dir / (job["id"] + ".previous.json"),
                            raw.decode("utf-8"),
                        )
                    if current:
                        self.jobs[key + "." + current["id"]] = {
                            **current,
                            "state": "superseded",
                        }
                    if context["awaiting"]:
                        job["state"] = "preflight"
                    else:
                        self._begin_starting(job)
                    self.jobs[key] = job
                    self.save_jobs()  # Commit the new owner before any dispatch; old helpers now refuse writes.
                    if job["state"] == "starting":
                        threading.Thread(
                            target=self.dispatch, args=(job,), daemon=True
                        ).start()
                    return {"job": job["id"]}
        finally:
            with self.lock:
                self.transitioning.discard(key)

    def recover(self, identifier, body):
        """Explicit recovery only: refresh undispatched feedback or resume a known idle session."""
        if (
            not isinstance(body, dict)
            or set(body) != {"id"}
            or not isinstance(body["id"], str)
            or not re.fullmatch("[a-f0-9]{32}", body["id"])
        ):
            raise ValueError("Invalid recovery request")
        with self.lock:
            job = self.job(identifier)
            if job["state"] == "superseded":
                raise ValueError("This browser job was replaced; refresh the briefing")
            if job.get("recovery_request") == body["id"]:
                return {"job": identifier}
            if not self.preflight or not self.chamber or job["date"] != self.today():
                raise ValueError("Only today’s connected workflow can be recovered")
            key = job["date"] + "." + job["kind"]
            if (
                job["state"] in ("starting", "uncertain", "complete")
                or identifier in self.preparing
                or key in self.transitioning
            ):
                raise ValueError(
                    "A request may still be running. Ask your administrator to check it; it won’t be sent again."
                )
            self.transitioning.add(key)
            session = job.get("session")
            expected_state = job["state"]
            expected_rev = job.get("preflight_revision", 0)
            expected_recovery = job.get("recovery_request")
            preflight_recovery = not session and expected_state in (
                "preflight",
                "stopped",
            )
            live_copy = None
            if preflight_recovery:
                self.preparing.add(identifier)
                live_copy = dict(self.jobs[key])

        try:
            if preflight_recovery:
                from goodmorning.briefings.briefing_job import context_path
                from goodmorning.briefings.briefing_preflight import (
                    answer,
                    has_committed_feedback,
                    initialize,
                )
                from goodmorning.briefings.briefing_stream import bounded_json

                target = context_path(self.runtime, identifier)
                context = bounded_json(target, 300_000) if target.exists() else None
                preflight_failed = False
                if (
                    context
                    and not context.get("awaiting")
                    and (context.get("feedback") or {}).get("saved") is True
                ):
                    # Feedback and context were already finalized before jobs.json left preflight.
                    pass
                elif (
                    context
                    and context.get("awaiting")
                    and context.get("browser_answer") is not None
                    and has_committed_feedback(self.runtime, live_copy, context)
                ):
                    # A saved input already amended the daily record or committed store feedback. Reconcile it, never discard it.
                    context = answer(self.runtime, live_copy, context["browser_answer"])
                else:
                    revision = live_copy.get("preflight_revision", 0) + 1
                    if context:
                        atomic_text(
                            self.job_dir / (identifier + f".context-r{revision}.json"),
                            json.dumps(context) + "\n",
                        )
                    live_copy["preflight_revision"] = revision
                    live_copy["state"] = "preflight"
                    with self.lock:
                        live = self.jobs.get(key)
                        if (
                            not live
                            or live["id"] != identifier
                            or live["state"] == "superseded"
                        ):
                            raise ValueError(
                                "This browser job was replaced; refresh the briefing"
                            )
                        if (
                            live["state"] != expected_state
                            or live.get("session")
                            or live.get("preflight_revision", 0) != expected_rev
                            or live.get("recovery_request") != expected_recovery
                        ):
                            raise ValueError(
                                "A request may still be running. Ask your administrator to check it; it won’t be sent again."
                            )
                        live.update(preflight_revision=revision, state="preflight")
                        self.save_jobs()
                        expected_state = "preflight"
                        expected_rev = revision
                    try:
                        context = initialize(self.runtime, live_copy)
                    except Exception as error:  # noqa: BLE001
                        preflight_failed = True
                        logging.getLogger(__name__).warning(
                            "briefing_recovery_preflight_failed (%s)",
                            type(error).__name__,
                        )

                with self.lock:
                    live = self.jobs.get(key)
                    if (
                        not live
                        or live["id"] != identifier
                        or live["state"] == "superseded"
                    ):
                        raise ValueError(
                            "This browser job was replaced; refresh the briefing"
                        )
                    if (
                        live["state"] != expected_state
                        or live.get("session")
                        or live.get("preflight_revision", 0) != expected_rev
                        or live.get("recovery_request") != expected_recovery
                    ):
                        raise ValueError(
                            "A request may still be running. Ask your administrator to check it; it won’t be sent again."
                        )
                    if preflight_failed:
                        live.update(state="stopped", recovery_request=body["id"])
                        self.save_jobs()
                        return {"job": identifier}
                    live["recovery_request"] = body["id"]
                    if context["awaiting"]:
                        live["state"] = "preflight"
                    else:
                        self._begin_starting(live)
                    self.save_jobs()
                    if live["state"] == "starting":
                        threading.Thread(
                            target=self.dispatch, args=(live,), daemon=True
                        ).start()
                    return {"job": identifier}

            status = self.status(identifier)
            if session and status["state"] == "stopped":
                forms, permissions = self.chamber.pending(session)
                if (
                    forms
                    or permissions
                    or self.chamber.control("session.status", sessionId=session)[
                        "sessionStatus"
                    ]["type"]
                    != "idle"
                ):
                    raise ValueError(
                        "The existing session must be idle with no pending inputs"
                    )
                with self.lock:
                    live = self.jobs.get(key)
                    if (
                        not live
                        or live["id"] != identifier
                        or live["state"] == "superseded"
                    ):
                        raise ValueError(
                            "This browser job was replaced; refresh the briefing"
                        )
                    if live.get("recovery_request") == body["id"]:
                        return {"job": identifier}
                    if (
                        live["state"] != expected_state
                        or live["state"] in ("starting", "uncertain", "complete")
                        or identifier in self.preparing
                        or live.get("session") != session
                        or live.get("recovery_request") != expected_recovery
                    ):
                        raise ValueError(
                            "A request may still be running. Ask your administrator to check it; it won’t be sent again."
                        )
                    previous = live["state"]
                    live["recovery_request"] = body["id"]
                    self._begin_starting(live)
                    self.save_jobs()  # Record intent before sending to the existing session.
                    threading.Thread(
                        target=self.continue_session,
                        args=(live, previous),
                        daemon=True,
                    ).start()
                return {"job": identifier}
            raise ValueError("This job does not need recovery")
        finally:
            with self.lock:
                self.transitioning.discard(key)
                if preflight_recovery:
                    self.preparing.discard(identifier)

    def park(self, identifier, session, forms):
        """Saves a briefing session's open questions, then closes them in the engine, as Chats.park
        does for conversations. The answer later continues the job from its checkpoint."""
        if not forms:
            return
        with self.lock:
            live = next(
                (job for job in self.jobs.values() if job["id"] == identifier), None
            )
            if (
                live is None
                or live.get("state") == "superseded"
                or self.jobs.get(live["date"] + "." + live["kind"]) is not live
            ):
                return
            job_key = live["date"] + "." + live["kind"]
            questions = live.setdefault("questions", [])
            known = {entry["id"] for entry in questions}
            questions.extend(
                {"id": form["id"], "form": form, "parked": True}
                for form in forms
                if form["id"] not in known
            )
            self.save_jobs()  # Saved before closing, so a crash in between loses nothing.
        for form in forms:
            if close_question(self.chamber, session, form["id"]) is False:
                with self.lock:
                    current = self.jobs.get(job_key)
                    if current is not live or current.get("state") == "superseded":
                        return
                    questions[:] = [
                        entry
                        for entry in questions
                        if entry["id"] != form["id"] or "answer" in entry
                    ]
                    self.save_jobs()

    def continue_session(self, job, previous, question=None):
        try:
            # The engine ends a run once its closed question is the last open input in that step.
            for _ in range(50 if question else 1):
                forms, permissions = self.chamber.pending(job["session"])
                idle = (
                    not forms
                    and not permissions
                    and self.chamber.control(
                        "session.status", sessionId=job["session"]
                    )["sessionStatus"]["type"]
                    == "idle"
                )
                if idle:
                    break
                time.sleep(0.2)
            if not idle:
                raise ValueError("Session changed before continuation")
            self.chamber.relocate(job["session"])
            site_models.apply_to_session(
                self.chamber, job["session"], job.get("model", site_models.DEFAULT)
            )
            prompt = self.prepared_prompt(job) + (
                "\n\n" + model_answer(question["form"], question["answer"])
                if question
                else ""
            )
        except Exception as error:  # noqa: BLE001
            # Nothing was sent, so this is not an uncertain dispatch: the question waits for the user again.
            _log_dispatch_failure("continue.prepare", error)
            with self.lock:
                job["state"] = previous
                self._clear_dispatch_tracking(job)
                if question:
                    question.pop("answer", None)
                self.save_jobs()
            return
        prompt_hash = hashlib.sha256(prompt.strip().encode()).hexdigest()
        with self.lock:
            job["prompt_hash"] = prompt_hash
            job["prompt_needed"] = (
                job.get("delivered_hashes", []).count(prompt_hash) + 1
            )
            job["pending_send"] = True
            job.setdefault("dispatch_nonce", secrets.token_hex(8))
            if question:
                job["uncertain_question"] = question["id"]
            else:
                job.pop("uncertain_question", None)
            self.save_jobs()
        try:
            result = self.chamber.control(
                "session.send", sessionId=job["session"], prompt=prompt
            )
            if result.get("promptDispatched") is not True:
                raise ValueError("Continuation was not confirmed")
        except Exception as error:  # noqa: BLE001
            unready = is_engine_unready_error(error)
            _log_dispatch_failure("continue.send", error)
            with self.lock:
                if unready:
                    job["state"] = previous
                    self._clear_dispatch_tracking(job)
                    if question:
                        question.pop("answer", None)
                else:
                    job["state"] = "uncertain"
                    job["uncertain_since"] = time.time()
                self.save_jobs()
            return
        with self.lock:
            job["state"] = "running"
            job["running_at"] = time.time()
            job.setdefault("delivered_hashes", []).append(prompt_hash)
            self._clear_dispatch_tracking(job)
            self.save_jobs()

    def job(self, identifier):
        with self.lock:
            job = next(
                (dict(j) for j in self.jobs.values() if j["id"] == identifier), None
            )
        if not job:
            raise ValueError("Unknown briefing job")
        return job

    def image_revision(self, job):
        path = self.runtime / "browser-images" / job["date"] / "manifest.json"
        if path.is_symlink() or path.parent.is_symlink():
            raise ValueError("Unsafe image manifest")
        return (
            f"{path.stat().st_mtime_ns}:{path.stat().st_size}"
            if path.is_file()
            else None
        )

    def preview_revision(self, checkpoint, job):
        return hashlib.sha256(
            json.dumps(
                [checkpoint, self.image_revision(job)],
                ensure_ascii=False,
                separators=(",", ":"),
            ).encode()
        ).hexdigest()[:24]

    def activity(self, identifier, checkpoint, kind):
        """Label and bar position for the step the job helper last recorded.
        A marker for another section than the preview's next one is stale and ignored."""
        path = self.job_dir / (identifier + ".activity.json")
        try:
            from goodmorning.briefings.briefing_stream import bounded_json

            step = bounded_json(path, 4_000) if path.exists() else None
        except (ValueError, OSError, UnicodeError):
            return None
        if not isinstance(step, dict):
            return None
        if not checkpoint:
            return (
                {
                    "progress": 12,
                    "progress_cap": 19,
                    "label": ui.text("Writing your greeting"),
                }
                if step.get("step") == "opening"
                else None
            )
        resolved, planned = len(checkpoint["outcomes"]), len(checkpoint["plan"])
        if step.get("step") in ("closing", "save") and resolved == planned:
            # The greeting is still empty here: this step writes it (the morning headline) and the opening.
            closing = (
                "Writing a closing note"
                if checkpoint["document"]["greeting"] != ""
                else "Writing your greeting"
                if kind == "gn"
                else "Writing today’s headline"
            )
            return (
                {"progress": 95, "progress_cap": 97, "label": ui.text(closing)}
                if step["step"] == "closing"
                else {
                    "progress": 97,
                    "progress_cap": 99,
                    "label": ui.text("Saving your briefing"),
                }
            )
        if step.get("position") != resolved:
            return None
        share, base = 75 / planned, 20 + 75 * resolved / planned
        if step["step"] == "images":
            label = ui.text(
                "Fetching {total} cover pictures"
                if step.get("pictures") == "covers"
                else "Fetching {total} story pictures",
                total=step["total"],
            )
            return {
                "progress": base,
                "progress_cap": base + share * 0.05,
                "label": label,
                "step_label": label,
            }
        if resolved == planned:
            return None
        tag = checkpoint["plan"][resolved][0]
        if step["step"] == "collect" and step.get("section") == tag:
            done, total = step["done"], max(step["total"], 1)
            label = ui.text(COLLECTING.get(tag, "Gathering this section’s sources"))
            if total > 1:
                label += " · " + ui.text(
                    "{done} of {total}", done=done + 1, total=total
                )
            return {
                "progress": base + share * (0.05 + 0.35 * done / total),
                "progress_cap": base + share * (0.05 + 0.35 * (done + 1) / total),
                "label": label,
                "step_label": label,
            }
        if step["step"] == "write" and step.get("section") == tag:
            count = step.get("count")
            one, many, none = WRITING.get(tag, ("Writing this section",) * 3)
            label = (
                ui.text(none)
                if not isinstance(count, int) or count == 0
                else ui.text(one)
                if count == 1
                else ui.text(many, count=count)
            )
            return {
                "progress": base + share * 0.45,
                "progress_cap": base + share * 0.95,
                "label": label,
                "step_label": label,
            }
        return None

    def settle_uncertain(self, identifier):
        """Resolve uncertain delivery from the engine's transcript without replaying it."""
        with self.lock:
            live = next(
                (entry for entry in self.jobs.values() if entry["id"] == identifier),
                None,
            )
            if not live or live["state"] != "uncertain":
                return
            key = live["date"] + "." + live["kind"]
            if self.jobs.get(key) is not live:
                return
            session = live.get("session")
            prompt_hash = live.get("prompt_hash")
            needed = live.get("prompt_needed", 1)
            pending_send = live.get("pending_send")
            attempt = live.get("dispatch_nonce")
            waited = time.time() - live.get("uncertain_since", 0)
        if not session or pending_send is False:
            with self.lock:
                current = self.jobs.get(key)
                if (
                    current is not live
                    or current["id"] != identifier
                    or current["state"] != "uncertain"
                    or current.get("dispatch_nonce") != attempt
                ):
                    return
                pending_question = current.get("uncertain_question")
                self._clear_dispatch_tracking(current)
                reopened = False
                if pending_question:
                    for entry in current.get("questions", []):
                        if entry["id"] == pending_question:
                            entry.pop("answer", None)
                            reopened = True
                            break
                current["state"] = "running" if reopened else "stopped"
                self.save_jobs()
            return
        if not self.chamber:
            return
        try:
            page = self.chamber.request(
                f"/api/session/{session}/message?type=user&limit=200&order=desc"
            )
            entries = page["data"]
            if prompt_hash:
                delivered = (
                    sum(
                        entry.get("type") == "user"
                        and isinstance(entry.get("text"), str)
                        and hashlib.sha256(entry["text"].strip().encode()).hexdigest()
                        == prompt_hash
                        for entry in entries
                    )
                    >= needed
                )
            elif pending_send is None:
                delivered = any(entry.get("type") == "user" for entry in entries)
            else:
                delivered = False
            if not delivered:
                engine_state = self.chamber.control(
                    "session.status", sessionId=session
                )["sessionStatus"]["type"]
                if engine_state != "idle" or waited < DELIVERY_GRACE:
                    return
        except Exception as error:  # noqa: BLE001
            if isinstance(error, HTTPError):
                try:
                    error.close()
                except Exception:  # noqa: BLE001
                    pass
            return
        with self.lock:
            current = self.jobs.get(key)
            if (
                current is not live
                or current["id"] != identifier
                or current["state"] != "uncertain"
                or current.get("dispatch_nonce") != attempt
            ):
                return
            pending_question = current.get("uncertain_question")
            self._clear_dispatch_tracking(current)
            if delivered:
                current["state"] = "running"
                current["running_at"] = current.get("running_at") or time.time()
                if prompt_hash:
                    current.setdefault("delivered_hashes", []).append(prompt_hash)
            else:
                reopened = False
                if pending_question:
                    for entry in current.get("questions", []):
                        if entry["id"] == pending_question:
                            entry.pop("answer", None)
                            reopened = True
                            break
                current["state"] = "running" if reopened else "stopped"
            self.save_jobs()

    def status(self, identifier):
        # One snapshot: preflight may finish or fail between two separate reads.
        with self.lock:
            job = self.job(identifier)
            preparing = identifier in self.preparing
        if job["state"] == "uncertain" and not preparing:
            self.settle_uncertain(identifier)
            with self.lock:
                job = self.job(identifier)
                preparing = identifier in self.preparing
        if job["state"] == "superseded":
            return {
                "state": "stopped",
                "progress": 0,
                "label": "This briefing was replaced. Refresh to open the new edition.",
                "forms": [],
                "permissions": [],
            }
        saved = self.source(job["date"], job["kind"]).is_file()

        def verified():
            """'ready' when the saved edition is verified, 'foreign' when a valid
            edition was saved outside this job, else 'invalid'. Records stay unchanged."""
            try:
                self.files(job["date"], job["kind"])
                if self.preflight:
                    from goodmorning.records.state import (
                        load_state,
                        parse_daily,
                        stat_answer,
                    )

                    run = parse_daily(
                        str(self.runtime / "daily" / (job["date"] + ".md"))
                    )[job["kind"]]
                    if (
                        not run["ran"]
                        or run["answer_file"]
                        != "daily/" + self.source(job["date"], job["kind"]).name
                    ):
                        return "invalid"
                    indexed = (
                        load_state(str(self.runtime))
                        .get("days", {})
                        .get(job["date"], {})
                        .get(job["kind"], {})
                    )
                    if (
                        any(
                            indexed.get(key) != run[key]
                            for key in ("ran", "session", "answer_file")
                        )
                        or indexed.get("sha1")
                        != stat_answer(str(self.source(job["date"], job["kind"])))[
                            "sha1"
                        ]
                    ):
                        return "invalid"
                    if run["session"] != job.get("session"):
                        return "foreign"
                if preview_path.exists():
                    document = native.parse(
                        self.source(job["date"], job["kind"]).read_text()
                    )
                    require_final(
                        self.runtime,
                        identifier,
                        job["date"],
                        job["kind"],
                        job.get("session"),
                        document,
                    )
            except (ValueError, OSError, UnicodeError):
                return "invalid"
            return "ready"

        invalid = "The saved edition is not readable. Your records are unchanged; ask your administrator to check its format."
        mismatch = "This edition was updated outside its briefing job and cannot be verified. Regenerate to replace it; your records are unchanged."
        preview_path = self.job_dir / (identifier + ".preview.json")
        if saved and job["state"] == "complete":
            reason = verified()
            if reason != "ready":
                return {
                    "state": "stopped",
                    "progress": 95,
                    "label": mismatch if reason == "foreign" else invalid,
                    "forms": [],
                    "permissions": [],
                    "regeneratable": self.preflight and job["date"] == self.today(),
                }
            return {
                "state": "ready",
                "progress": 100,
                "label": "Your briefing is ready",
                "forms": [],
                "permissions": [],
            }

        def complete():
            with self.lock:
                if self.jobs[job["date"] + "." + job["kind"]]["id"] != identifier:
                    return self.status(
                        identifier
                    )  # An older poll must never complete its replacement.
                self.jobs[job["date"] + "." + job["kind"]]["state"] = "complete"
                self.save_jobs()
                # Only this job's verified transient preview; never delete unrelated records.
                if preview_path.exists() and not preview_path.is_symlink():
                    preview_path.unlink()
                for name in (".activity.json", ".news.json", ".exclude_urls.txt"):
                    transient = self.job_dir / (identifier + name)
                    if transient.exists() and not transient.is_symlink():
                        transient.unlink()
            from goodmorning.briefings.briefing_job import timed

            timed(self.runtime, identifier, "ready")
            return self.status(identifier)

        if (
            self.preflight
            and saved
            and job["state"] == "running"
            and verified() == "ready"
        ):
            # Ready at the verified save: the memory tidy and link reply that follow need no wait (#253).
            return complete()
        result = {
            "state": job["state"],
            "progress": 5,
            "label": "Opening your secretary’s desk",
            "forms": [],
            "permissions": [],
            "language": job.get("language"),
            "date": job["date"],
            "kind": job["kind"],
        }
        if preparing:
            return {**result, "state": "starting", "label": ui.text(result["label"])}
        if job["state"] == "preflight":
            from goodmorning.briefings.briefing_job import context_path
            from goodmorning.briefings.briefing_stream import bounded_json

            context = bounded_json(context_path(self.runtime, identifier), 300_000)
            return {
                **result,
                "state": "waiting",
                "label": ui.text("Before your briefing"),
                "forms": [context["form"]] if context["awaiting"] else [],
                "reservation_required": False,
                "recovery": "Refresh task list" if job["kind"] == "gn" else None,
                "recovery_action": "refresh" if job["kind"] == "gn" else None,
            }
        checkpoint = None
        if preview_path.exists():
            try:
                checkpoint = load_preview(preview_path)
                resolved, planned = len(checkpoint["outcomes"]), len(checkpoint["plan"])
                result.update(
                    preview_revision=self.preview_revision(checkpoint, job),
                    image_revision=self.image_revision(job),
                    progress=20 + 75 * resolved / planned,
                    label=f"{resolved} of {planned} sections resolved"
                    if resolved == planned
                    else f"Preparing {checkpoint['plan'][resolved][1]}",
                )
                if resolved < planned:
                    tag = checkpoint["plan"][resolved][0]
                    result["section"] = tag
                    result["scene"] = loader_scene(tag)
            except (ValueError, OSError, UnicodeError, TypeError, KeyError):
                result.update(
                    preview_error="The preview is unreadable. Preserve it and inspect the briefing session."
                )
        result.update(self.activity(identifier, checkpoint, job["kind"]) or {})
        if job.get("running_at"):
            result["elapsed"] = max(0, int(time.time() - job["running_at"]))
        if job.get("session") and self.chamber:
            try:
                forms, permissions = self.chamber.pending(job["session"])
                self.park(identifier, job["session"], forms)
                forms = parked_forms(self.job(identifier).get("questions", []))
                receipts = job.get("replied_inputs", [])
                permissions = [
                    permission
                    for permission in permissions
                    if "permission:" + permission["id"] not in receipts
                ]
                state = (
                    None
                    if forms or permissions
                    else self.chamber.control(
                        "session.status", sessionId=job["session"]
                    )["sessionStatus"]["type"]
                )
            except Exception as error:  # noqa: BLE001
                if isinstance(error, HTTPError):
                    try:
                        error.close()
                    except Exception:  # noqa: BLE001
                        pass
                if job["state"] == "stopped":
                    # A definitively stopped job has no running work; never revert it to uncertain.
                    result.update(
                        state="stopped",
                        label="Regeneration stopped before the new briefing was saved. Your previous briefing is preserved."
                        if "replacement" in job
                        else "Preparation stopped before an edition was saved. Continue the conversation, or ask your administrator for help.",
                    )
                else:
                    result.update(
                        state="uncertain",
                        label="The secretary connection is unavailable. Completed preview sections remain readable; ask your administrator to check the conversation.",
                    )
                    return result
            else:
                result.update(forms=forms, permissions=permissions)
                if forms or permissions:
                    result.update(
                        state="waiting", label="Your secretary needs your answer"
                    )
                    if job["state"] not in ("starting", "uncertain"):
                        result["reservation_required"] = False
                else:
                    if state == "idle" and job["state"] == "running":
                        reason = verified() if saved else "invalid"
                        if reason == "ready":
                            return (
                                complete()
                            )  # Saved just after this poll's first check.
                        else:
                            replacement = "replacement" in job
                            result.update(
                                state="stopped",
                                label="Regeneration stopped before the new briefing was saved. Your previous briefing is preserved."
                                if replacement
                                else mismatch
                                if reason == "foreign"
                                else invalid
                                if saved
                                else "Preparation stopped before an edition was saved. Continue the conversation, or ask your administrator for help.",
                            )
                    elif state == "idle" and job["state"] == "stopped":
                        # Code's prepare failed before anything was sent to this session.
                        result.update(
                            label="Regeneration stopped before the new briefing was saved. Your previous briefing is preserved."
                            if "replacement" in job
                            else "Preparation stopped before an edition was saved. Continue the conversation, or ask your administrator for help."
                        )
        elif job.get("session") and job["state"] != "stopped":
            result.update(
                state="uncertain",
                label="The secretary is not connected. Completed preview sections remain readable; ask your administrator to check the conversation.",
            )
        elif job["state"] == "stopped":
            result.update(
                label="Regeneration stopped before the new briefing was saved. Your previous briefing is preserved."
                if "replacement" in job
                else "Preparation stopped before an edition was saved. Continue the conversation, or ask your administrator for help."
            )
        if result["state"] == "uncertain":
            result["label"] = (
                "The connection was interrupted and a request may still be running. Ask your administrator before retrying."
            )
        if (
            self.preflight
            and job["date"] == self.today()
            and result["state"] == "stopped"
            and job["state"] not in ("starting", "uncertain", "complete")
        ):
            result["recovery"] = (
                "Continue existing session" if job.get("session") else "Prepare again"
            )
            result["recovery_action"] = "resume" if job.get("session") else "restart"
        result["regeneratable"] = (
            self.preflight
            and job["date"] == self.today()
            and result["state"] == "stopped"
            and job["state"] not in ("starting", "uncertain")
        )
        result["label"] = ui.text(result["label"])
        return result

    def reply(self, identifier, category, request_id, body):
        job = self.job(identifier)
        if job["state"] == "superseded":
            raise ValueError("This browser job was replaced; refresh the briefing")
        key = job["date"] + "." + job["kind"]
        if job["state"] == "preflight" and category == "form":
            if identifier in self.preparing or key in self.transitioning:
                raise ValueError(
                    "This feedback form changed; review the current task list"
                )
            from goodmorning.briefings.briefing_job import context_path
            from goodmorning.briefings.briefing_preflight import answer
            from goodmorning.briefings.briefing_stream import bounded_json

            with self.lock:
                live = self.jobs[key]
                if live["id"] != identifier:
                    raise ValueError(
                        "This browser job was replaced; refresh the briefing"
                    )
                if identifier in self.preparing or key in self.transitioning:
                    raise ValueError(
                        "This feedback form changed; review the current task list"
                    )
                if live["state"] != "preflight":
                    return {"answered": True}
                context = bounded_json(context_path(self.runtime, identifier), 300_000)
                if not context.get("form") or request_id != context["form"]["id"]:
                    raise ValueError(
                        "This feedback form changed; review the current task list"
                    )
                context = answer(self.runtime, live, body["answer"])
                if context.get("cancelled"):
                    live["state"] = "stopped"
                else:
                    self._begin_starting(live)
                self.save_jobs()
                if live["state"] == "starting":
                    threading.Thread(
                        target=self.dispatch, args=(live,), daemon=True
                    ).start()
            return {"answered": True}
        if not job.get("session") or category not in ("form", "permission"):
            raise ValueError("Invalid reply target")
        if category + ":" + request_id in job.get("replied_inputs", []):
            return {"answered": True}
        forms, permissions = self.chamber.pending(job["session"])
        if category == "form":
            self.park(identifier, job["session"], forms)
            with self.lock:
                live = self.jobs[job["date"] + "." + job["kind"]]
                if live["id"] != identifier:
                    raise ValueError(
                        "This browser job was replaced; refresh the briefing"
                    )
                question = next(
                    (
                        entry
                        for entry in live.get("questions", [])
                        if entry["id"] == request_id and entry.get("parked")
                    ),
                    None,
                )
                if not question:
                    raise ValueError(
                        "This request is no longer pending in this briefing session"
                    )
                if "answer" in question:
                    return {"answered": True}
                if key in self.transitioning or live["state"] in (
                    "starting",
                    "uncertain",
                ):
                    raise ValueError("Wait for the briefing to settle before answering")
                question["answer"] = valid_answer(question["form"], body.get("answer"))
                previous = live["state"]
                self._begin_starting(live, question=question)
                self.save_jobs()
            # An answer after the day has passed still finishes this edition under its own date.
            threading.Thread(
                target=self.continue_session,
                args=(live, previous, question),
                daemon=True,
            ).start()
            return {"answered": True}
        pending = forms if category == "form" else permissions
        if not any(item["id"] == request_id for item in pending):
            raise ValueError(
                "This request is no longer pending in this briefing session"
            )
        if category == "form":
            body = {"answer": body["answer"]}
        else:
            if body.get("decision") not in ("once", "reject"):
                raise ValueError(
                    "Only explicit one-time approval or rejection is allowed"
                )
            body = {"decision": body["decision"]}
        self.chamber.request(
            f"/api/session/{job['session']}/{category}/{request_id}/reply", body
        )
        with self.lock:
            live = self.jobs[job["date"] + "." + job["kind"]]
            if live["id"] != identifier:
                return {
                    "answered": True
                }  # The old reply must never alter the replacement's input receipts.
            live.setdefault("replied_inputs", []).append(category + ":" + request_id)
            self.save_jobs()
        return {"answered": True}


class ThreadingHTTPServer(_ThreadingHTTPServer):
    """Bounded threaded loopback server: absorbs browser connection bursts without unbounded threads."""

    daemon_threads = True
    request_queue_size = 64
    request_wait_seconds = 2.0

    def __init__(self, *args, max_workers=24, **kwargs):
        self.slots = threading.BoundedSemaphore(max_workers)
        super().__init__(*args, **kwargs)

    def process_request(self, request, client_address):
        if not self.slots.acquire(timeout=self.request_wait_seconds):
            data = json.dumps(
                {"error": "Server is busy; try again shortly."},
                separators=(",", ":"),
            ).encode()
            try:
                request.sendall(
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\n"
                    b"Cache-Control: no-store\r\nRetry-After: 1\r\nConnection: close\r\nContent-Length: "
                    + str(len(data)).encode()
                    + b"\r\n\r\n"
                    + data
                )
            except OSError:
                pass  # A disconnected peer must not stop the listener.
            finally:
                self.shutdown_request(request)
            return
        try:
            super().process_request(request, client_address)
        except Exception:
            self.slots.release()
            raise

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self.slots.release()


def serve_live(app, port, *, gateway_key=None, public_origins=()):
    if bool(gateway_key) != bool(public_origins):
        raise ValueError(
            "A public backend requires both a gateway key and explicit HTTPS origins"
        )
    if not gateway_key:
        app.chats.source = "local viewer"

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        disable_nagle_algorithm = True

        def setup(self):
            super().setup()
            self.connection.settimeout(60)

        def select_language(self):
            if gateway_key:
                selected = ui.language(self.headers.get("X-GoodMorning-Language", "en"))
            else:
                path = app.runtime / "website-language.json"
                if path.is_symlink():
                    raise ValueError("Unsafe website language file")
                selected = (
                    ui.language(json.loads(path.read_text())["language"])
                    if path.is_file()
                    else "en"
                )
            ui.CURRENT.set(selected)

        def select_color_schemes(self):
            if gateway_key:
                selected = site_colors.validate(
                    {
                        "style": self.headers.get(
                            "X-GoodMorning-Style", site_colors.DEFAULT["style"]
                        ),
                        "day": self.headers.get(
                            "X-GoodMorning-Day-Scheme", site_colors.DEFAULT["day"]
                        ),
                        "night": self.headers.get(
                            "X-GoodMorning-Night-Scheme", site_colors.DEFAULT["night"]
                        ),
                    }
                )
            else:
                selected = site_colors.read(app.runtime)
            site_colors.CURRENT.set(selected)

        def arrived(self):
            """When a queued message reached the gateway, which only the gateway can say."""
            value = (
                self.headers.get("X-GoodMorning-Requested-At") if gateway_key else None
            )
            return timestamp(float(value)) if value else None

        def authorized(self, mutation=False):
            if gateway_key:
                # The public gateway authenticates sessions and checks per-session CSRF.
                # Direct loopback access is still denied, even for another agent account.
                return (
                    secrets.compare_digest(
                        self.headers.get("Authorization", ""), "Bearer " + gateway_key
                    )
                    and self.headers.get("X-GoodMorning-Origin") in public_origins
                )
            origin = f"http://127.0.0.1:{self.server.server_port}"
            return (
                self.headers.get("Host") == origin.removeprefix("http://")
                and self.headers.get("Origin", origin) == origin
                and (
                    self.headers.get("Sec-Fetch-Site") != "cross-site"
                    or (
                        not mutation
                        and self.headers.get("Sec-Fetch-Mode") == "navigate"
                    )
                )
                and (
                    not mutation
                    or (
                        self.headers.get("Origin") == origin
                        and secrets.compare_digest(
                            self.headers.get("X-Briefing-CSRF", ""), app.csrf
                        )
                    )
                )
            )

        def respond(
            self,
            data,
            status=200,
            content_type="application/json",
            resource=None,
            compress=False,
            cache="no-store",
            location=None,
            vary=None,
            owner=None,
            etag=None,
            weak_etag=False,
            csp=None,
            precompressed_encoding=None,
            extra_headers=None,
        ):
            if not isinstance(data, bytes):
                if isinstance(data, dict):
                    data = {
                        key: ui.text(value)
                        if key in ("error", "label", "recovery")
                        and isinstance(value, str)
                        else value
                        for key, value in data.items()
                    }
                data = json.dumps(data).encode()
            if content_type.startswith("text/html"):
                compress = False
            if etag is not None:
                tag = etag
            elif weak_etag:
                owner_scope = owner or ui_json.local_owner_tag(app.runtime)
                tag = (
                    'W/"'
                    + hashlib.sha256(owner_scope.encode() + b"\0" + data).hexdigest()[
                        :32
                    ]
                    + '"'
                )
            elif cache != "no-store":
                tag = (
                    resource.etag
                    if resource
                    else '"' + hashlib.sha256(data).hexdigest() + '"'
                )
            else:
                tag = None
            wants_gzip = (
                False
                if precompressed_encoding
                else accepts_gzip(self.headers.get("Accept-Encoding", ""))
            )
            if (
                tag
                and tag.startswith("W/")
                and any(
                    value.strip().removeprefix("W/") in (tag.removeprefix("W/"), "*")
                    for value in self.headers.get("If-None-Match", "").split(",")
                )
            ):
                status = 304
                encoded = False
                content_encoding = None
                compressed = data
            elif precompressed_encoding:
                encoded = False
                content_encoding = precompressed_encoding
                compressed = data
            else:
                if wants_gzip and resource is not None:
                    compressed = resource.compressed
                elif wants_gzip and compress:
                    compressed = gzip.compress(data, compresslevel=4, mtime=0)
                else:
                    compressed = data
                encoded = wants_gzip and len(compressed) < len(data)
                content_encoding = "gzip" if encoded else None
            if tag and encoded and not tag.startswith("W/"):
                tag = tag[:-1] + '-gzip"'
            if (
                status != 304
                and tag
                and any(
                    value.strip().removeprefix("W/") in (tag.removeprefix("W/"), "*")
                    for value in self.headers.get("If-None-Match", "").split(",")
                )
            ):
                status = 304
            if not precompressed_encoding:
                data = compressed if encoded else data
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            if status != 304:
                self.send_header("Content-Length", str(len(data)))
            self.send_header("Connection", "close")
            self.send_header("Cache-Control", cache)
            self.send_header("Content-Language", ui.current())
            if location:
                self.send_header("Location", location)
            if vary:
                self.send_header("Vary", vary)
            elif resource or compress or precompressed_encoding:
                self.send_header("Vary", "Accept-Encoding")
            if content_encoding and status != 304:
                self.send_header("Content-Encoding", content_encoding)
            if tag:
                self.send_header("ETag", tag)
            if owner:
                self.send_header("X-GoodMorning-Owner", owner)
            if extra_headers:
                for header_name, header_val in extra_headers.items():
                    self.send_header(header_name, header_val)
            self.send_header("X-Content-Type-Options", "nosniff")
            self.send_header(
                "Referrer-Policy",
                "same-origin"
                if content_type.startswith("text/html")
                else "no-referrer",
            )
            # Desk icons are data: URIs inside the stylesheets, as behind the gateway.
            self.send_header(
                "Content-Security-Policy",
                csp
                or "default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'",
            )
            self.end_headers()
            if self.command != "HEAD" and status != 304:
                self.wfile.write(data)

        def respond_offline_json(self, kind):
            owner = ui_json.local_owner_tag(app.runtime)
            try:
                snapshot_data = ui_json.offline_json(app, kind)
            except ValueError:
                return self.respond(
                    {"error": "No saved offline briefing"},
                    404,
                    owner=owner,
                )
            if snapshot_data is None:
                return self.respond(
                    {"error": "This briefing is being checked; try again shortly."},
                    503,
                    owner=owner,
                )
            encoded_body = json.dumps(snapshot_data).encode()
            tag = '"' + hashlib.sha256(owner.encode() + encoded_body).hexdigest() + '"'
            return self.respond(
                encoded_body,
                content_type="application/json",
                compress=True,
                cache="no-store",
                vary="Accept, Accept-Encoding",
                owner=owner,
                etag=tag,
            )

        def do_HEAD(self):
            self.do_GET()

        def do_GET(self):
            if not self.authorized():
                return self.respond({"error": "Forbidden"}, 403)
            parsed = urlsplit(self.path)
            path = parsed.path
            try:
                # Fast path for immutable/static `/rune-app/` and `/assets/` hits:
                # they never depend on per-request language or color-scheme files on disk.
                rune_asset = rune_app.RUNE_APP_ROUTE.fullmatch(path)
                if rune_asset:
                    found = rune_app.read_static_asset(
                        rune_asset[1], self.headers.get("Accept-Encoding", "")
                    )
                    if found is not None:
                        data, mime, is_immutable, pre_enc, asset_etag = found
                        compressible_mime = mime.startswith(
                            (
                                "text/",
                                "application/json",
                                "application/wasm",
                                "image/svg+xml",
                                "font/ttf",
                            )
                        )
                        return self.respond(
                            data,
                            content_type=mime,
                            compress=pre_enc is None and compressible_mime,
                            precompressed_encoding=pre_enc,
                            vary="Accept-Encoding",
                            etag=asset_etag,
                            cache="public, max-age=31536000, immutable"
                            if is_immutable
                            else "no-cache",
                        )
                    self.select_language()
                    return self.respond({"error": "Not found"}, 404)
                if path.startswith("/assets/"):
                    resource = app.resources.paths.get(path)
                    if resource:
                        return self.respond(
                            resource.data,
                            content_type=resource.mime,
                            resource=resource,
                            cache="public, max-age=31536000, immutable",
                        )
                    resource = app.resources.alias(path)
                    if resource:
                        return self.respond(
                            resource.data,
                            content_type=resource.mime,
                            resource=resource,
                            cache="no-cache",
                        )
                self.select_language()
                self.select_color_schemes()
                is_offline = path.startswith("/offline/")
                if rune_app.RUNE_PAGE_ROUTES.fullmatch(path) and not (
                    is_offline and ui_json.wants_json(parsed.query, self.headers)
                ):
                    if not rune_app.dist_available():
                        return self.respond(
                            {"error": "GoodMorning web bundle is not available."},
                            503,
                        )
                    return self.respond(
                        rune_app.render_shell(
                            app.csrf,
                            ui.current(),
                            appearance=site_colors.current(),
                            default_route=path
                            if path not in ("/", "/index.html")
                            else None,
                            is_offline=is_offline,
                            asset_urls=app.resources.urls,
                            timezone=app.zone,
                            now=app.now() if app.now else None,
                        ),
                        content_type="text/html; charset=utf-8",
                        vary="Accept-Encoding, Cookie",
                        owner=ui_json.local_owner_tag(app.runtime),
                        csp=rune_app.RUNE_SHELL_CSP,
                        extra_headers=(
                            {rune_app.RUNE_SHELL_HEADER: "1"} if gateway_key else None
                        ),
                    )
                if path == "/api/language":
                    return self.respond({"language": ui.current()})
                if path == "/api/model":
                    return self.respond({"model": site_models.current()})
                if path == "/api/color-schemes":
                    return self.respond(site_colors.current())
                if path == "/api/avatar":
                    return self.respond(app.avatar_settings())
                if path == "/api/location":
                    return self.respond(app.location_settings())
                if path == "/api/location/search":
                    query = parse_qs(parsed.query, keep_blank_values=True).get(
                        "q", [""]
                    )[0]
                    try:
                        return self.respond(app.search_locations(query))
                    except ValueError as error:
                        return self.respond({"error": str(error)}, 400)
                    except Exception:
                        return self.respond(
                            {"error": site_location.SEARCH_UNAVAILABLE_MESSAGE}, 503
                        )
                avatar_image = re.fullmatch(
                    r"/api/avatar/image/([a-f0-9]{64})\.png", path
                )
                if avatar_image:
                    image = find_image(app.runtime, avatar_image[1])
                    if image:
                        return self.respond(
                            image,
                            content_type="image/png",
                            owner=ui_json.local_owner_tag(app.runtime),
                        )
                    return self.respond(
                        {"error": "Not found"},
                        404,
                        owner=ui_json.local_owner_tag(app.runtime),
                    )
                if path == "/api/release":
                    return self.respond(release_info(), compress=True)
                if path == "/api/release/seen":
                    return self.respond(
                        {"version": app.release_seen(), "enabled": True}
                    )
                activity = re.fullmatch(ACTIVITY_PATH, path)
                if activity:
                    return self.respond(
                        activity_snapshot(app, activity[1], activity[2])
                    )
                if path == "/api/day":
                    return self.respond({"date": app.today(), "timezone": app.zone})
                if path == "/api/reminders":
                    hours = parse_qs(parsed.query).get("hours", ["3"])
                    if hours not in (["3"], ["24"]):
                        return self.respond({"error": "Invalid reminder window"}, 400)
                    return self.respond(schedule.upcoming(app, int(hours[0])))
                if path == "/api/ideas":
                    ids = parse_qs(parsed.query).get("ids", [""])[0]
                    return self.respond(
                        ideas.states(app, ids.split(",") if ids else [])
                    )
                if path == "/api/briefing-reminders":
                    return self.respond(app.reminder_state())
                lines = re.fullmatch(
                    r"/api/briefing-reminders/lines/([a-f0-9]{32})", path
                )
                if lines:
                    try:
                        return self.respond(app.reminders.status(lines[1]))
                    except Unknown:
                        return self.respond({"error": "Not found"}, 404)
                if path == "/api/app-profile":
                    return self.respond(app.app_profile())
                if path == "/api/app-chat":
                    return self.respond({"chat": app.chats.latest("secretary")})
                if path == "/api/chat-uploads-check":
                    ids_param = parse_qs(parsed.query).get("ids", [""])[0]
                    ids = [item for item in ids_param.split(",") if item]
                    if not ids:
                        return self.respond({"error": "Missing upload ids"}, 400)
                    missing, files = [], []
                    for identifier in ids:
                        try:
                            found = app.chats.uploads.get(identifier)
                        except ValueError:
                            missing.append(identifier)
                        else:
                            files.append(
                                {key: found[key] for key in ("id", "name", "size")}
                            )
                    return self.respond({"missing": missing, "files": files})
                if path == "/api/app-schedule":
                    return self.respond(schedule.compact(app), compress=True)
                if path == "/api/app-briefings":
                    return self.respond(app_briefings.summary(app), compress=True)
                if path == "/api/app-weather":
                    from goodmorning.weather import widget

                    return self.respond(widget(app.runtime))
                if path == "/api/notes":
                    return self.respond(
                        app.notes.listing(app.chat_state), compress=True
                    )
                if path == "/api/notes/batch":
                    return self.respond(app.notes.batch(app.profile().get("timezone")))
                if path == "/api/activity":
                    return self.respond(
                        {"activity": []},
                        compress=True,
                        cache="private, no-cache",
                        vary="Accept-Encoding, Cookie",
                        weak_etag=True,
                    )
                if path == "/api/ui/bootstrap":
                    query = parse_qs(parsed.query, keep_blank_values=True)
                    if set(query) - {"page"} or len(query.get("page", [""])) != 1:
                        return self.respond({"error": "Invalid bootstrap query"}, 400)
                    page_name = query.get("page", [None])[0] or None
                    try:
                        payload = ui_json.bootstrap_json(app, page_name)
                    except ValueError as error:
                        return self.respond({"error": str(error)}, 400)
                    return self.respond(
                        payload,
                        compress=True,
                        cache="private, no-cache",
                        vary="Accept-Encoding, Cookie",
                        weak_etag=True,
                        owner=ui_json.local_owner_tag(app.runtime),
                    )
                if path == "/api/about-me":
                    return self.respond(
                        ui_json.about_me_json(app),
                        compress=True,
                        cache="private, no-cache",
                        vary="Accept-Encoding, Cookie",
                        weak_etag=True,
                    )
                api_letter = re.fullmatch(
                    r"/api/letters(?:/(\d{4}-\d{2}-\d{2}))?", path
                )
                if api_letter:
                    week = api_letter[1]
                    if week is None and parsed.query:
                        query = parse_qs(parsed.query, keep_blank_values=True)
                        if set(query) - {"week"} or len(query.get("week", [""])) != 1:
                            raise ValueError("Invalid letter query")
                        week = query["week"][0] or None
                        if week and not re.fullmatch(r"\d{4}-\d{2}-\d{2}", week):
                            raise ValueError("Invalid letter week")
                    return self.respond(
                        ui_json.letters_json(app, week),
                        compress=True,
                        cache="private, no-cache",
                        vary="Accept-Encoding, Cookie",
                        weak_etag=True,
                    )
                if path == "/api/schedule":
                    raw_query = parse_qs(parsed.query, keep_blank_values=True)
                    ui_json.parse_format_param(raw_query)
                    sched_query = {k: v for k, v in raw_query.items() if k != "format"}
                    mode, offset = schedule.schedule_query(sched_query)
                    return self.respond(
                        ui_json.schedule_json(app, offset, mode),
                        compress=True,
                        cache="private, no-cache",
                        vary="Accept, Accept-Encoding, Cookie",
                        weak_etag=True,
                    )
                if path == "/api/queue":
                    # Standalone viewers have no shared gateway waiting line.
                    return self.respond({"queue": [], "depth": 0})
                if path == "/api/chats":
                    return self.respond(
                        {**app.chat_settings(), "chats": app.chats.listing()},
                        compress=True,
                        cache="private, no-cache",
                        vary="Accept-Encoding, Cookie",
                        weak_etag=True,
                    )
                attachment_image = IMAGE_ROUTE.fullmatch(path)
                if attachment_image:
                    data, mime = app.chats.uploads.image(attachment_image[1])
                    return self.respond(data, content_type=mime)
                chat_status = re.fullmatch(r"/api/chats/([a-f0-9]{32})/status", path)
                if chat_status:
                    return self.respond(
                        app.chats.status(chat_status[1], include_messages=False),
                        compress=True,
                    )
                chat = re.fullmatch(r"/api/chats/([a-f0-9]{32})", path)
                if chat:
                    try:
                        limit = int(parse_qs(parsed.query).get("limit", ["100"])[0])
                    except ValueError:
                        return self.respond({"error": "Invalid limit"}, 400)
                    return self.respond(
                        app.chats.status(chat[1], limit=limit),
                        compress=True,
                        cache="private, no-cache",
                        vary="Accept-Encoding, Cookie",
                        weak_etag=True,
                    )
                job = re.fullmatch(r"/api/jobs/([0-9a-f]{32})", path)
                if job:
                    return self.respond(app.status(job[1]), compress=True)
                preview = re.fullmatch(r"/api/jobs/([0-9a-f]{32})/preview", path)
                if preview:
                    query = parse_qs(parsed.query, keep_blank_values=True)
                    ui_json.parse_format_param(query)
                    try:
                        after = int(query.get("after", ["-1"])[0])
                    except ValueError:
                        return self.respond({"error": "Invalid preview offset"}, 400)
                    return self.respond(
                        ui_json.preview_json(app, preview[1], after),
                        compress=True,
                        vary="Accept, Accept-Encoding",
                    )
                existing = re.fullmatch(
                    r"/api/edition/(\d{4}-\d{2}-\d{2})/(gm|gn)", path
                )
                if existing:
                    if ui_json.wants_json(parsed.query, self.headers):
                        return self.respond(
                            ui_json.edition_json(app, existing[1], existing[2]),
                            compress=True,
                            cache="private, no-cache",
                            vary="Accept, Accept-Encoding, Cookie",
                            weak_etag=True,
                        )
                    app.source(existing[1], existing[2])
                    item = app.jobs.get(existing[1] + "." + existing[2])
                    return self.respond(
                        {
                            "job": item["id"] if item else None,
                            "regeneration_request": item.get("regeneration_request")
                            if item
                            else None,
                        },
                        vary="Accept",
                    )
                old = re.fullmatch(
                    r"(/(?:offline/|d/\d{4}-\d{2}-\d{2}/)?(?:gm|gn))\.html", path
                )
                if old:
                    # Briefing pages moved to clean addresses; bookmarks, apps and notifications keep the old ones.
                    return self.respond(
                        b"",
                        308,
                        location=old[1] + ("?" + parsed.query if parsed.query else ""),
                    )
                api_offline = re.fullmatch(r"/api/offline/(gm|gn)", path)
                if api_offline:
                    return self.respond_offline_json(api_offline[1])
                offline = re.fullmatch(r"/offline/(gm|gn)", path)
                if offline and ui_json.wants_json(parsed.query, self.headers):
                    return self.respond_offline_json(offline[1])
                edition = re.fullmatch(r"/d/(\d{4}-\d{2}-\d{2})/(gm|gn)\.json", path)
                if edition:
                    date, kind = edition.groups()
                    source = app.source(date, kind)
                    if source.exists() and source.suffix == ".json":
                        return self.respond(
                            app.files(date, kind)[f"{kind}.json"],
                            content_type="application/json; charset=utf-8",
                            compress=True,
                        )
                shared_media = re.fullmatch(r"/media/([a-f0-9]{64}\.webp)", path)
                if shared_media:
                    data = app.image(shared_media[1])
                    if data is not None:
                        return self.respond(
                            data,
                            content_type="image/webp",
                            cache="private, max-age=31536000, immutable",
                            owner=ui_json.local_owner_tag(app.runtime),
                        )
                thumbnail = re.fullmatch(r"/media/thumb-v1/([a-f0-9]{64}\.webp)", path)
                if thumbnail:
                    data = app.thumbnail(thumbnail[1])
                    if data is not None:
                        return self.respond(
                            data,
                            content_type="image/webp",
                            cache="private, max-age=31536000, immutable",
                            owner=ui_json.local_owner_tag(app.runtime),
                        )
                media = re.fullmatch(
                    r"/d/(\d{4}-\d{2}-\d{2})/(media/[a-f0-9]+\.webp)", path
                )
                if media:
                    app.source(media[1], "gm")
                    data = (
                        app.image(media[2].removeprefix("media/"))
                        if re.fullmatch(r"media/[a-f0-9]{64}\.webp", media[2])
                        else None
                    )
                    if data:
                        return self.respond(
                            data,
                            content_type="image/webp",
                            cache="private, max-age=31536000, immutable",
                            owner=ui_json.local_owner_tag(app.runtime),
                        )
                resource = app.resources.paths.get(path)
                if resource:
                    return self.respond(
                        resource.data,
                        content_type=resource.mime,
                        resource=resource,
                        cache="public, max-age=31536000, immutable",
                    )
                resource = app.resources.alias(path)
                if resource:
                    return self.respond(
                        resource.data,
                        content_type=resource.mime,
                        resource=resource,
                        cache="no-cache",
                    )
                return self.respond({"error": "Not found"}, 404)
            except ValueError:
                return self.respond({"error": "Edition or request unavailable"}, 404)
            except Exception:  # noqa: BLE001
                return self.respond(
                    {
                        "error": "Secretary connection unavailable; your saved records are unchanged"
                    },
                    503,
                )

        def do_POST(self):
            path = urlsplit(self.path).path
            if not self.authorized(True):
                return self.respond({"error": "Forbidden"}, 403)
            try:
                self.select_language()
                self.select_color_schemes()
                avatar_upload = AVATAR_UPLOAD_ROUTE.fullmatch(path)
                if avatar_upload:
                    if (
                        self.headers.get("Transfer-Encoding")
                        or len(self.headers.get_all("Content-Length", [])) != 1
                    ):
                        raise ValueError("Invalid upload")
                    length = int(self.headers["Content-Length"])
                    if length > MAX_AVATAR_BYTES:
                        return self.respond(
                            {"error": "Avatar images must be 5 MB or smaller."}, 413
                        )
                    if (
                        length <= 0
                        or self.headers.get("Content-Type")
                        != "application/octet-stream"
                    ):
                        raise ValueError("Invalid upload")
                    data = self.rfile.read(length)
                    if len(data) != length:
                        raise ValueError("Incomplete upload")
                    return self.respond(app.upload_avatar(data, avatar_upload[1]), 201)
                upload = UPLOAD_ROUTE.fullmatch(path)
                if upload:
                    if (
                        self.headers.get("Transfer-Encoding")
                        or len(self.headers.get_all("Content-Length", [])) != 1
                    ):
                        raise ValueError("Invalid upload")
                    length = int(self.headers["Content-Length"])
                    if length > MAX_UPLOAD_BYTES:
                        return self.respond(
                            {"error": "Files must be 50 MB or smaller."}, 413
                        )
                    if (
                        length < 0
                        or self.headers.get("Content-Type")
                        != "application/octet-stream"
                    ):
                        raise ValueError("Invalid upload")
                    if not app.chamber:
                        raise ValueError("The secretary is not connected")
                    name = upload_name(urlsplit(self.path).query)
                    return self.respond(
                        app.chats.uploads.receive(upload[1], name, self.rfile, length),
                        201,
                    )
                if (
                    self.headers.get("Transfer-Encoding")
                    or len(self.headers.get_all("Content-Length", [])) != 1
                ):
                    raise ValueError("Invalid input")
                length = int(self.headers["Content-Length"])
                limit = (
                    DROPPED_BODY_BYTES
                    if gateway_key and DROPPED_ROUTE.fullmatch(path)
                    else 20000
                )
                if not 0 < length <= limit or (
                    self.headers.get("Content-Type") != "application/json"
                ):
                    raise ValueError("Invalid input")
                raw = self.rfile.read(length)
                if len(raw) != length:
                    raise ValueError("Incomplete request")
                body = json.loads(raw)
                if path == "/api/release/seen":
                    if (
                        not isinstance(body, dict)
                        or set(body) != {"version"}
                        or body["version"] is None
                    ):
                        raise ValueError("Invalid release version")
                    return self.respond(
                        {"version": app.release_seen(body["version"]), "enabled": True}
                    )
                if path == "/api/language":
                    if not isinstance(body, dict) or set(body) != {"language"}:
                        raise ValueError("Invalid language choice")
                    selected = ui.language(body["language"])
                    atomic_text(
                        app.runtime / "website-language.json",
                        json.dumps({"language": selected}) + "\n",
                    )
                    ui.CURRENT.set(selected)
                    return self.respond({"language": selected})
                if path == "/api/model":
                    return self.respond(
                        {
                            "error": "Model selection is automatic from the website language."
                        },
                        405,
                    )
                if path == "/api/color-schemes":
                    selected = site_colors.validate(body)
                    site_colors.write(app.runtime, selected)
                    site_colors.CURRENT.set(selected)
                    return self.respond(selected)
                if path == "/api/generate":
                    requested_at = (
                        self.headers.get("X-GoodMorning-Requested-At")
                        if gateway_key
                        else None
                    )
                    return self.respond(
                        app.start(
                            body["date"],
                            body["kind"],
                            float(requested_at) if requested_at is not None else None,
                        ),
                        202,
                    )
                if path == "/api/regenerate":
                    from goodmorning.briefings.briefing_preflight import (
                        PreflightConflictError,
                    )

                    try:
                        return self.respond(app.regenerate(body), 202)
                    except PreflightConflictError:
                        raise
                    except ValueError as error:
                        return self.respond({"error": str(error)}, 409)
                recovery = re.fullmatch(r"/api/jobs/([a-f0-9]{32})/recover", path)
                if recovery:
                    return self.respond(app.recover(recovery[1], body), 202)
                if path == "/api/schedule/tick":
                    try:
                        return self.respond(schedule.tick(app, body))
                    except ValueError as error:
                        if str(error).startswith(
                            ("write_conflict", "unknown_occurrence", "not_found")
                        ):
                            return self.respond(
                                {
                                    "error": "Couldn’t save — this task changed since the page loaded. Refresh and try again."
                                },
                                409,
                            )
                        raise
                if path == "/api/ideas/close":
                    try:
                        return self.respond(ideas.close(app, body))
                    except ValueError as error:
                        if str(error).startswith(("write_conflict", "not_found")):
                            return self.respond(
                                {
                                    "error": "Couldn’t save — this idea changed since the page loaded. Refresh and try again."
                                },
                                409,
                            )
                        raise
                if path == "/api/chats":
                    return self.respond(app.chats.start(body, self.arrived()), 202)
                if path == "/api/briefing-reminders/lines":
                    return self.respond(app.reminders.start(body), 202)
                if path == "/api/notes":
                    return self.respond(app.notes.save(body))
                if path == "/api/notes/sorted":
                    return self.respond(app.notes.mark(body))
                if path == "/api/about-me":
                    try:
                        return self.respond(about_me.save(app, body))
                    except about_me.Invalid as error:
                        return self.respond({"error": str(error)}, 400)
                if path == "/api/avatar":
                    if set(body) != {"avatar"}:
                        raise ValueError("Choose a secretary avatar")
                    return self.respond({"avatar": app.set_avatar(body["avatar"])})
                if path == "/api/location":
                    allowed = {
                        "city",
                        "timezone",
                        "region",
                        "country_code",
                        "latitude",
                        "longitude",
                        "name",
                        "admin1",
                    }
                    if not isinstance(body, dict):
                        return self.respond(
                            {"error": site_location.INVALID_MESSAGE}, 400
                        )
                    if set(body) == {"query"} and isinstance(body.get("query"), str):
                        payload = body["query"]
                    elif (
                        body
                        and set(body) <= allowed
                        and "city" in body
                        and "timezone" in body
                    ):
                        payload = body
                    else:
                        return self.respond(
                            {"error": site_location.INVALID_MESSAGE}, 400
                        )
                    try:
                        return self.respond(app.set_location(payload))
                    except ValueError as error:
                        return self.respond({"error": str(error)}, 400)
                    except Exception:
                        return self.respond(
                            {"error": site_location.SEARCH_UNAVAILABLE_MESSAGE}, 503
                        )
                chat = re.fullmatch(r"/api/chats/([a-f0-9]{32})/messages", path)
                if chat:
                    return self.respond(
                        app.chats.send(chat[1], body, self.arrived()), 202
                    )
                dropped = DROPPED_ROUTE.fullmatch(path)
                if dropped:
                    # Only the gateway reports what its queue dropped; a local page never can.
                    if not gateway_key:
                        return self.respond({"error": "Forbidden"}, 403)
                    return self.respond(app.chats.drop(dropped[1], body))
                setting = re.fullmatch(
                    r"/api/chats/([a-f0-9]{32})/settings/([0-9]{1,9})/claim", path
                )
                if setting:
                    return self.respond(
                        app.chats.claim_setting(setting[1], int(setting[2]), body)
                    )
                applied = re.fullmatch(
                    r"/api/chats/([a-f0-9]{32})/settings/([0-9]{1,9})/applied", path
                )
                if applied:
                    # Only the gateway applies widget requests; a page never reports one.
                    if not gateway_key:
                        return self.respond({"error": "Forbidden"}, 403)
                    try:
                        result = app.chats.setting_applied(
                            applied[1], int(applied[2]), body
                        )
                    except ValueError as error:
                        # The gateway sends a report again unless it is gone for good (404).
                        if str(error).startswith("runtime_busy"):
                            return self.respond({"error": "busy"}, 503)
                        if str(error) in (
                            "Unknown conversation",
                            "Unknown settings request",
                        ):
                            return self.respond({"error": "gone"}, 404)
                        raise
                    return self.respond(result)
                chat_seen = re.fullmatch(r"/api/chats/([a-f0-9]{32})/seen", path)
                if chat_seen:
                    return self.respond(app.chats.seen(chat_seen[1]))
                if path == "/api/admin/outreach":
                    # Root-only: the public gateway never forwards /api/admin routes.
                    return self.respond(app.chats.outreach(body), 201)
                chat_reply = re.fullmatch(
                    r"/api/chats/([a-f0-9]{32})/(form|permission)/([A-Za-z0-9_]+)/reply",
                    path,
                )
                if chat_reply:
                    return self.respond(app.chats.reply(*chat_reply.groups(), body))
                reply = re.fullmatch(
                    r"/api/jobs/([0-9a-f]{32})/(form|permission)/([A-Za-z0-9_]+)/reply",
                    path,
                )
                if reply:
                    return self.respond(app.reply(*reply.groups(), body))
                return self.respond({"error": "Not found"}, 404)
            except (ValueError, KeyError, TypeError) as error:
                from goodmorning.briefings.briefing_preflight import (
                    PreflightConflictError,
                )

                if isinstance(error, PreflightConflictError):
                    return self.respond(
                        {
                            "error": "Couldn’t save — your tasks changed since this check-in opened. Tap Refresh task list and try again."
                        },
                        409,
                    )
                return self.respond(
                    {
                        "error": "This request is out of date or invalid. Refresh and try again."
                    },
                    400,
                )
            except Exception:  # noqa: BLE001
                return self.respond(
                    {
                        "error": "Reply could not be confirmed. Refresh its status before trying again."
                    },
                    503,
                )

        def log_message(self, *_):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    threading.Thread(
        target=expire_forever,
        args=(app.chats.uploads, app.chats.attachment_ids),
        daemon=True,
    ).start()
    print(f"Private live viewer: http://127.0.0.1:{server.server_port}", flush=True)
    try:
        server.serve_forever()
    finally:
        server.server_close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--secretary-dir", type=Path, required=True)
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument("--gateway-key-file", type=Path)
    parser.add_argument("--public-origin", action="append", default=[])
    args = parser.parse_args()
    runtime = args.secretary_dir.expanduser().resolve()
    # One bridge per runtime, including across processes: double clicks/restarts
    # must not create independent sessions for the same edition.
    import fcntl

    job_dir = runtime / "browser-jobs"
    if job_dir.is_symlink():
        raise ValueError("Unsafe job directory")
    job_dir.mkdir(mode=0o700, exist_ok=True)
    lock_path = job_dir / "server.lock"
    if lock_path.is_symlink():
        raise ValueError("Unsafe lock path")
    with lock_path.open("a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SystemExit("A live briefing server already owns this runtime")
        key = (
            args.gateway_key_file.read_text().strip() if args.gateway_key_file else None
        )
        if key and not re.fullmatch("[A-Za-z0-9_-]{43}", key):
            raise ValueError("Invalid gateway key")
        if any(
            not re.fullmatch(r"https://[a-z0-9.-]+", origin)
            for origin in args.public_origin
        ):
            raise ValueError("Public origins must be explicit HTTPS hostnames")
        serve_live(
            BrowserApp(runtime, None, preflight=True),
            args.port,
            gateway_key=key,
            public_origins=tuple(args.public_origin),
        )


if __name__ == "__main__":
    main()
