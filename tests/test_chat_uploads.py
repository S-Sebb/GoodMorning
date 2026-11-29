"""Native attachments, streamed limits and account isolation using synthetic files."""

import io
import itertools
import json
import os
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch
from urllib.error import HTTPError
from urllib.parse import quote
from urllib.request import Request

from support import TEMP_ROOT, GatewayFixture, ImmediateThread, MockChamber, QuickServer

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.security.briefing_gateway import DROPPED_KEY
from goodmorning.web.bridge_json import read_json
from goodmorning.web.briefing_chat import NEW_MODES, Chats
from goodmorning.web.briefing_server import BrowserApp, serve_live
from goodmorning.web.chat_uploads import (
    MAX_UPLOAD_BYTES,
    RETENTION_SECONDS,
    UploadReader,
    Uploads,
    upload_name,
)


class RepeatedBytes:
    def __init__(self, size):
        self.remaining = size
        self.largest_read = 0

    def read(self, size):
        self.largest_read = max(self.largest_read, size)
        count = min(size, self.remaining)
        self.remaining -= count
        return b"x" * count


class BridgeJSONTests(unittest.TestCase):
    def test_native_file_data_is_discarded_but_envelopes_and_escaped_text_survive(self):
        value = {
            "data": [
                {
                    "text": 'Literal "data": "keep this" and \\ and 中文',
                    "files": [{"data": 'abc\\"def', "name": "a.txt"}],
                }
            ],
            "cursor": {"next": None},
        }
        expected = {
            "data": [
                {
                    "text": value["data"][0]["text"],
                    "files": [{"data": "", "name": "a.txt"}],
                }
            ],
            "cursor": {"next": None},
        }
        raw = json.dumps(value).encode()
        for size in range(1, 34):
            chunks = iter(
                raw[index : index + size] for index in range(0, len(raw), size)
            )

            class Reader:
                def read(self, _):
                    return next(chunks, b"")  # noqa: B023

            self.assertEqual(read_json(Reader(), attachment_data=True), expected)

    def test_large_attachment_receipt_stays_small_and_text_limit_still_applies(self):
        chunks = iter(
            itertools.chain(
                [b'{"data":{"id":"msg_synthetic","payload":{"files":[{"data":"'],
                itertools.repeat(b"e" * 65536, 1100),
                [b'","name":"large.txt"}]}}}'],
            )
        )

        class Reader:
            def read(self, _):
                return next(chunks, b"")

        result = read_json(Reader(), limit=200, attachment_data=True)
        self.assertEqual(result["data"]["id"], "msg_synthetic")
        self.assertEqual(result["data"]["payload"]["files"][0]["data"], "")
        with self.assertRaises(ValueError):
            read_json(
                io.BytesIO(json.dumps({"text": "x" * 201}).encode()),
                limit=200,
                attachment_data=True,
            )
        self.assertEqual(
            read_json(io.BytesIO(b'{"data":"ordinary response"}')),
            {"data": "ordinary response"},
        )


class UploadTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        (self.root / "setup-consent.json").write_text("{}")
        self.uploads = Uploads(self.root)
        self.file_id = "f" * 32
        patcher = patch(
            "goodmorning.web.briefing_chat.threading.Thread", ImmediateThread
        )
        patcher.start()
        self.addCleanup(patcher.stop)

    def upload(self, name="notes.txt", data=b"Synthetic notes", identifier=None):
        return self.uploads.receive(
            identifier or self.file_id, name, io.BytesIO(data), len(data)
        )

    def chats(self):
        chamber = MockChamber(self.root)
        return Chats(self.root, chamber), chamber

    def test_exact_limit_streams_and_larger_upload_is_rejected_before_read(self):
        data = RepeatedBytes(MAX_UPLOAD_BYTES)
        entry = self.uploads.receive(self.file_id, "large.txt", data, MAX_UPLOAD_BYTES)
        self.assertEqual(entry["size"], MAX_UPLOAD_BYTES)
        self.assertLessEqual(data.largest_read, 65536)
        with self.assertRaises(ValueError):
            self.uploads.receive("a" * 32, "large.txt", data, MAX_UPLOAD_BYTES + 1)
        self.assertFalse((self.uploads.directory / ("a" * 32)).exists())
        self.upload(identifier="a" * 32, data=b"x")
        chats, _ = self.chats()
        chats.start(
            {
                "id": "b" * 32,
                "mode": "secretary",
                "text": "",
                "attachments": [self.file_id, "a" * 32],
            }
        )
        self.assertEqual(chats.status("b" * 32)["state"], "idle")
        self.assertEqual(
            sum(
                entry["size"]
                for entry in chats.get("b" * 32)["turns"][0]["attachments"]
            ),
            MAX_UPLOAD_BYTES + 1,
        )

    def test_private_permissions_empty_files_restart_and_idempotent_upload(self):
        entry = self.upload(data=b"")
        self.assertEqual(self.upload(data=b""), entry)
        self.assertEqual(Uploads(self.root).get(self.file_id), entry)
        directory = self.uploads.directory / self.file_id
        for path in (directory, directory / "files"):
            self.assertEqual(path.stat().st_mode & 0o777, 0o700)
        for path in (directory / "metadata.json", directory / "files" / "notes.txt"):
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
        with self.assertRaises(ValueError):
            self.upload(data=b"Different data")
        self.assertEqual((directory / "files" / "notes.txt").read_bytes(), b"")

    def test_partial_upload_does_not_leave_a_file_or_attachment(self):
        with self.assertRaises(ValueError):
            self.uploads.receive(self.file_id, "notes.txt", io.BytesIO(b"partial"), 100)
        self.assertFalse((self.uploads.directory / self.file_id).exists())
        with self.assertRaises(ValueError):
            UploadReader(io.BytesIO(b""), 1).read(10)

    def test_images_use_content_not_filename_and_active_formats_are_not_served(self):
        for index, (data, mime) in enumerate(
            (
                (b"\x89PNG\r\n\x1a\n", "image/png"),
                (b"\xff\xd8\xff", "image/jpeg"),
                (b"GIF89a", "image/gif"),
                (b"RIFFxxxxWEBP", "image/webp"),
            )
        ):
            identifier = format(index, "032x")
            entry = self.upload(name="image.txt", data=data, identifier=identifier)
            self.assertEqual(entry["mime"], mime)
            self.assertEqual(self.uploads.image(identifier), (data, mime))
        for data in (b'<svg onload="alert(1)"></svg>', b"<html>not an image</html>"):
            identifier = "a" * 32 if data.startswith(b"<svg") else "b" * 32
            entry = self.upload(name="image.png", data=data, identifier=identifier)
            self.assertNotIn("mime", entry)
            with self.assertRaises(ValueError):
                self.uploads.image(identifier)

    def test_paths_remote_urls_symlinks_and_cross_account_ids_are_rejected(self):
        for name in ("../secret", "..", "/etc/passwd", "a\\b", "a\x00b", "a\nb"):
            with self.assertRaises(ValueError):
                upload_name("name=" + quote(name, safe=""))
        self.upload()
        other = self.root / "other"
        other.mkdir()
        with self.assertRaises(ValueError):
            Uploads(other).get(self.file_id)
        chats, chamber = self.chats()
        for values in (
            [self.file_id, self.file_id],
            ["file:///etc/passwd"],
            ["https://example.test/file"],
            [{}],
        ):
            with self.assertRaises(ValueError):
                chats.start(
                    {
                        "id": "a" * 32,
                        "mode": "secretary",
                        "text": "",
                        "attachments": values,
                    }
                )
        self.assertEqual(chamber.calls, [])
        path = self.uploads.directory / self.file_id / "files" / "notes.txt"
        path.unlink()
        path.symlink_to(self.root / "other")
        with self.assertRaises(ValueError):
            self.uploads.get(self.file_id)

    def test_all_modes_send_native_files_without_leaking_paths_to_browser(self):
        self.upload(name="资料 <img>.txt")
        chats, chamber = self.chats()
        for index, mode in enumerate(NEW_MODES):
            chat = format(index, "032x")
            body = {"id": chat, "mode": mode, "text": "", "attachments": [self.file_id]}
            chats.start(body)
            chats.start(body)
            path, payload = chamber.replies[-1]
            self.assertTrue(path.endswith("/prompt"))
            self.assertEqual(payload["files"], self.uploads.files([self.file_id]))
            self.assertIn(
                f"Native session ID: {chats.get(chat)['session']}\n", payload["text"]
            )
            self.assertNotIn(f"Native session ID: {chat}", payload["text"])
            self.assertEqual(
                chamber.sessions[chats.get(chat)["session"]]["agent"], "secretary"
            )
            status = chats.status(chat)
            # A setup turn that ends without a question gets setup's own question.
            self.assertEqual(
                status["state"], "waiting" if mode == "initialize" else "idle"
            )
            self.assertEqual(
                status["messages"][0]["attachments"][0]["name"], "资料 <img>.txt"
            )
            self.assertNotIn(str(self.root), json.dumps(status))
            self.assertEqual(len(chamber.replies), index + 1)
            with self.assertRaises(ValueError):
                chats.start({**body, "attachments": []})
        chat = format(NEW_MODES.index("secretary"), "032x")
        body = {"id": "a" * 32, "text": "Please review", "attachments": [self.file_id]}
        chats.send(chat, body)
        chats.send(chat, body)
        self.assertEqual(len(chamber.replies), len(NEW_MODES) + 1)
        self.assertIn("Please review", chats.status(chat)["messages"][-2]["text"])
        self.upload(name="second.txt", data=b"Second file", identifier="e" * 32)
        chats.send(chat, {"id": "b" * 32, "text": "", "attachments": ["e" * 32]})
        chats.send(chat, {"id": "c" * 32, "text": "", "attachments": [self.file_id]})
        for path, payload in chamber.replies:
            session = path.split("/")[3]
            self.assertIn(f"Native session ID: {session}\n", payload["text"])
        messages = chats.status(chat)["messages"]
        self.assertEqual(messages[-4]["attachments"][0]["name"], "second.txt")
        self.assertEqual(messages[-2]["attachments"][0]["name"], "资料 <img>.txt")
        self.assertEqual(Chats(self.root, chamber).status(chat)["state"], "idle")

    def test_uploads_expire_after_30_days_and_chats_show_them_as_removed(self):
        image = "a" * 32
        self.upload(
            name="photo.png", data=b"\x89PNG\r\n\x1a\nSynthetic", identifier=image
        )
        self.upload(name="fresh.txt", data=b"Fresh", identifier="b" * 32)
        chats, chamber = self.chats()
        chat = "c" * 32
        chats.start(
            {
                "id": chat,
                "mode": "secretary",
                "text": "Look",
                "attachments": [image, "b" * 32],
            }
        )
        sent = chamber.replies[-1][1]["files"]
        abandoned = self.uploads.directory / ("d" * 32)
        abandoned.mkdir()  # an upload interrupted before its metadata landed
        unrelated = self.uploads.directory / "notes"
        unrelated.mkdir()
        outside = self.root / "outside"
        outside.mkdir()
        (outside / "keep.txt").write_text("Synthetic")
        link = self.uploads.directory / ("e" * 32)
        link.symlink_to(outside)
        old = time.time() - RETENTION_SECONDS - 60
        for path in (self.uploads.directory / image, abandoned, unrelated):
            os.utime(path, (old, old))
        os.utime(link, (old, old), follow_symlinks=False)
        self.uploads.expire()
        self.uploads.expire()  # A tombstone stays as it is.
        self.assertEqual(
            sorted(path.name for path in self.uploads.directory.iterdir()),
            ["a" * 32, "b" * 32, "d" * 32, "e" * 32, "notes"],
        )
        for gone in (image, "d" * 32):
            self.assertEqual(
                [path.name for path in (self.uploads.directory / gone).iterdir()],
                ["expired"],
            )
        # An expired ID never takes new content, so the old chat can't show another file.
        with self.assertRaises(ValueError):
            self.upload(name="photo.png", data=b"Other", identifier=image)
        # A week on, only the tombstones a conversation still names remain.
        self.uploads.expire(
            now=time.time() + 8 * 24 * 60 * 60, referenced=chats.attachment_ids()
        )
        self.assertEqual(
            sorted(path.name for path in self.uploads.directory.iterdir()),
            ["a" * 32, "b" * 32, "e" * 32, "notes"],
        )
        self.assertTrue((outside / "keep.txt").exists())
        removed, kept = chats.status(chat)["messages"][0]["attachments"]
        self.assertEqual(
            removed, {"id": image, "name": "photo.png", "size": 17, "removed": True}
        )
        self.assertEqual(kept, {"id": "b" * 32, "name": "fresh.txt", "size": 5})
        with self.assertRaises(ValueError):
            self.uploads.image(image)
        # The engine stored its own copy when the message was sent; a follow-up still works.
        chats.send(chat, {"id": "f" * 32, "text": "And now?"})
        self.assertEqual(chats.status(chat)["state"], "idle")
        self.assertEqual(len(sent), 2)

    def test_attachment_followup_refreshes_an_old_release_without_losing_files(self):
        self.upload()
        chats, chamber = self.chats()
        chat = "a" * 32
        chats.start({"id": chat, "mode": "secretary", "text": "Synthetic task"})
        session = chats.get(chat)["session"]
        chamber.sessions[session]["directory"] = "/opt/goodmorning/releases/old"
        chats.send(
            chat,
            {"id": "b" * 32, "text": "Finish its setup", "attachments": [self.file_id]},
        )
        path, payload = chamber.replies[-1]
        self.assertEqual(path, f"/api/session/{session}/prompt")
        self.assertIn("Workflow refresh: true", payload["text"])
        self.assertIn(f"Native session ID: {session}\n", payload["text"])
        self.assertEqual(payload["files"], self.uploads.files([self.file_id]))
        self.assertEqual(
            chats.status(chat)["messages"][-2]["attachments"][0]["id"], self.file_id
        )

    def test_uncertain_native_dispatch_is_not_replayed(self):
        self.upload()
        chats, chamber = self.chats()
        chamber.fail = True
        body = {
            "id": "a" * 32,
            "mode": "secretary",
            "text": "Review",
            "attachments": [self.file_id],
        }
        with patch.object(chamber, "request", wraps=chamber.request) as request:
            chats.start(body)
            self.assertEqual(chats.status(body["id"])["state"], "uncertain")
            chats.start(body)
        self.assertEqual(
            sum(call.args[0].endswith("/prompt") for call in request.call_args_list), 1
        )
        self.assertEqual(
            sum(action == "session.create" for action, _ in chamber.calls), 1
        )

    def test_existing_image_history_gets_preview_metadata_without_rewriting_records(
        self,
    ):
        self.upload(name="existing.png", data=b"\x89PNG\r\n\x1a\n")
        chats, _ = self.chats()
        chat = "a" * 32
        chats.start(
            {"id": chat, "mode": "secretary", "text": "", "attachments": [self.file_id]}
        )
        item = chats.get(chat)
        del item["turns"][0]["attachments"][0]["mime"]
        chats.save()
        before = chats.path.read_bytes()
        self.assertEqual(
            chats.status(chat)["messages"][0]["attachments"][0]["mime"], "image/png"
        )
        self.assertEqual(chats.path.read_bytes(), before)


class UploadHTTPTests(unittest.TestCase):
    def setUp(self):
        self.fixture = GatewayFixture()
        self.fixture.setUp()
        self.addCleanup(self.fixture.doCleanups)
        self.runtime = self.fixture.root / "secretary"
        self.runtime.mkdir()
        (self.runtime / "setup-consent.json").write_text("{}")
        self.chamber = MockChamber(self.runtime)
        self.app = BrowserApp(self.runtime, self.chamber)
        ready = threading.Event()
        servers = []

        def server(*args):
            created = QuickServer(*args)
            servers.append(created)
            ready.set()
            return created

        with (
            patch("goodmorning.web.briefing_server.ThreadingHTTPServer", server),
            patch("builtins.print"),
        ):
            worker = threading.Thread(
                target=serve_live,
                args=(self.app, 0),
                kwargs={
                    "gateway_key": self.fixture.key,
                    "public_origins": ("https://gm.example.test",),
                },
                daemon=True,
            )
            worker.start()
            self.assertTrue(ready.wait(2))
        self.backend = servers[0]
        self.addCleanup(self.backend.server_close)
        self.addCleanup(self.backend.shutdown)
        (self.fixture.root / "backends.json").write_text(
            json.dumps(
                {
                    self.fixture.id: {
                        "port": self.backend.server_port,
                        "key": self.fixture.key,
                    }
                }
            )
        )

    def test_account_scoped_progress_endpoint_survives_unrenderable_transcript(self):
        path = "/api/chats/" + "a" * 32 + "/status"
        self.assertEqual(self.fixture.request(path)[0], 401)
        self.fixture.permanent()
        with patch("goodmorning.web.briefing_chat.threading.Thread", ImmediateThread):
            self.app.chats.start(
                {"id": "a" * 32, "mode": "secretary", "text": "Synthetic prompt"}
            )
        control = self.chamber.control

        def without_transcript(action, **body):
            if action == "session.messages":
                raise ValueError("Upstream response exceeds limit")
            return control(action, **body)

        with patch.object(self.chamber, "control", side_effect=without_transcript):
            self.assertEqual(
                json.loads(self.fixture.request(path.removesuffix("/status"))[2])[
                    "state"
                ],
                "unavailable",
            )
            code, _, raw = self.fixture.request(path)
            self.assertEqual(code, 200)
            progress = json.loads(raw)
            self.assertEqual(progress["state"], "idle")
            self.assertNotIn("messages", progress)
            self.assertNotIn("Synthetic prompt", raw.decode())
            self.assertEqual(
                self.fixture.request("/api/chats/" + "b" * 32 + "/status")[0], 404
            )

    def request_upload(
        self,
        data=b"Synthetic upload",
        *,
        name="notes.txt",
        headers=None,
        identifier="f" * 32,
        route="/api/chat-uploads/",
    ):
        fixture = self.fixture
        values = {
            "Host": "gm.example.test",
            "X-Forwarded-Proto": "https",
            "X-Real-IP": "192.0.2.1",
            "Cookie": fixture.cookie or "",
            "Origin": "https://gm.example.test",
            "X-Briefing-CSRF": fixture.csrf or "",
            "Content-Type": "application/octet-stream",
        }
        values.update(headers or {})
        path = route + identifier + "?name=" + quote(name, safe="")
        try:
            response = fixture.opener.open(
                Request(
                    f"http://127.0.0.1:{fixture.server.server_port}" + path,
                    data=data,
                    headers=values,
                ),
                timeout=10,
            )
        except HTTPError as error:
            response = error
        with response:
            return response.status, json.load(response)

    def test_gateway_upload_and_native_chat_roundtrip_preserve_json_limits(self):
        self.fixture.permanent()
        status, entry = self.request_upload()
        self.assertEqual(status, 201)
        self.assertIsNone(self.fixture.gateway.ticket())
        self.assertEqual(self.app.chats.uploads.get(entry["id"]), entry)
        with patch("goodmorning.web.briefing_chat.threading.Thread", ImmediateThread):
            status, _, _ = self.fixture.request(
                "/api/chats",
                {
                    "id": "a" * 32,
                    "mode": "secretary",
                    "text": "Read this",
                    "attachments": [entry["id"]],
                },
            )
        self.assertEqual(status, 202)
        status, _, raw = self.fixture.request("/api/chats/" + "a" * 32)
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(raw)["messages"][0]["attachments"], [entry])
        self.assertEqual(
            self.fixture.request("/api/avatar", {"avatar": "x" * 20000})[0], 400
        )
        self.assertEqual(
            self.fixture.request("/api/fs/upload", {"path": "/tmp/unsafe"})[0], 403
        )

    def test_linked_phone_uploads_with_its_token_and_sends_the_files(self):
        from goodmorning.security import app_link

        self.fixture.permanent()
        pairing = app_link.pair(self.fixture.store, "Pixel 7")
        app_link.confirm(self.fixture.store, self.fixture.id, pairing["code"])
        token = app_link.claim(self.fixture.store, pairing["secret"])["token"]
        phone = {
            "Cookie": "",
            "Origin": "",
            "X-Briefing-CSRF": "",
            "X-GoodMorning-App": token,
        }

        def upload(data=b"Synthetic upload", **options):
            return self.request_upload(
                data,
                route="/api/app/chat-uploads/",
                headers={**phone, **options.pop("headers", {})},
                **options,
            )

        self.assertEqual(upload(headers={"X-GoodMorning-App": "gma_wrong"})[0], 403)
        status, refused = upload(
            b"", headers={"Content-Length": str(MAX_UPLOAD_BYTES + 1)}
        )
        self.assertEqual(
            (status, refused["error"]), (413, "Files must be 50 MB or smaller.")
        )
        self.assertEqual(upload(name="../private.txt")[0], 400)
        self.assertEqual(list(self.app.chats.uploads.directory.iterdir()), [])
        status, entry = upload()
        self.assertEqual(status, 201)
        self.assertEqual(self.app.chats.uploads.get(entry["id"]), entry)
        cookie, self.fixture.cookie = self.fixture.cookie, None
        try:
            with patch(
                "goodmorning.web.briefing_chat.threading.Thread", ImmediateThread
            ):
                status, _, raw = self.fixture.request(
                    "/api/app/chat",
                    {"text": "", "attachments": [entry["id"]]},
                    headers={
                        "Origin": "",
                        "Sec-Fetch-Site": "",
                        "X-GoodMorning-App": token,
                    },
                )
        finally:
            self.fixture.cookie = cookie
        self.assertEqual(status, 202, raw)
        chat = json.loads(raw)["chat"]
        status, _, raw = self.fixture.request("/api/chats/" + chat)
        self.assertEqual(json.loads(raw)["messages"][0]["attachments"], [entry])
        # While other work holds the slot, a message is queued and acknowledged before the backend reads it,
        # so a missing or another account's upload is refused now rather than after the widget closed.
        with self.fixture.store.db() as db:
            db.execute(
                "INSERT OR REPLACE INTO metadata VALUES (?,?)",
                (
                    "generation",
                    json.dumps(
                        {
                            "user": self.fixture.other,
                            "host": "gm.example.test",
                            "kind": "gm",
                        }
                    ),
                ),
            )
        cookie, self.fixture.cookie = self.fixture.cookie, None
        try:
            for attachments, expected in (
                ([entry["id"], "e" * 32], 400),
                ([entry["id"]], 202),
                ([entry["id"]], 202),  # The same draft again joins the queue once.
            ):
                status, _, raw = self.fixture.request(
                    "/api/app/chat",
                    {
                        "text": "Again",
                        "chat": chat,
                        "attachments": attachments,
                        "id": "d" * 32,
                    },
                    headers={
                        "Origin": "",
                        "Sec-Fetch-Site": "",
                        "X-GoodMorning-App": token,
                    },
                )
                self.assertEqual(status, expected, raw)
        finally:
            self.fixture.cookie = cookie
        queued = json.loads(raw)
        self.assertEqual((queued.get("queued"), queued.get("depth")), (True, 1), queued)
        # The same draft ID with other words or files is an edit: refused, never silently dropped.
        cookie, self.fixture.cookie = self.fixture.cookie, None
        try:
            for changed in ({"text": "Again, edited"}, {"attachments": []}):
                status, _, raw = self.fixture.request(
                    "/api/app/chat",
                    {
                        "text": "Again",
                        "chat": chat,
                        "attachments": [entry["id"]],
                        "id": "d" * 32,
                        **changed,
                    },
                    headers={
                        "Origin": "",
                        "Sec-Fetch-Site": "",
                        "X-GoodMorning-App": token,
                    },
                )
                self.assertEqual(status, 409, raw)
                self.assertIn("already sent", json.loads(raw)["error"])
            # The backend trims the text, so extra spaces are the same message.
            status, _, raw = self.fixture.request(
                "/api/app/chat",
                {
                    "text": "  Again \n",
                    "chat": chat,
                    "attachments": [entry["id"]],
                    "id": "d" * 32,
                },
                headers={
                    "Origin": "",
                    "Sec-Fetch-Site": "",
                    "X-GoodMorning-App": token,
                },
            )
            self.assertEqual(status, 202, raw)
        finally:
            self.fixture.cookie = cookie
        # A new conversation's mode is part of the message too.
        start = {
            "id": "c" * 32,
            "mode": "secretary",
            "text": "Start",
            "attachments": [entry["id"]],
        }
        self.assertEqual(self.fixture.request("/api/chats", start)[0], 202)
        self.assertEqual(self.fixture.request("/api/chats", start)[0], 202)
        status, _, raw = self.fixture.request(
            "/api/chats", {**start, "mode": "initialize"}
        )
        self.assertEqual(status, 409, raw)

    def test_a_queued_send_never_outlives_an_upload_tombstone(self):
        from goodmorning.security.briefing_gateway import QUEUED_SEND_SECONDS
        from goodmorning.web.chat_uploads import TOMBSTONE_SECONDS

        self.assertLess(QUEUED_SEND_SECONDS * 4, TOMBSTONE_SECONDS)
        gateway = self.fixture.gateway
        now = time.time()

        def waiting(kind, age, files=("f" * 32,)):
            return {
                "kind": kind,
                "candidate": {
                    "user": self.fixture.id,
                    "host": "gm.example.test",
                    "chat": kind[0] * 32,
                },
                "user": self.fixture.id,
                "host": "gm.example.test",
                "path": "/api/chats",
                "body": {"id": "a" * 32, "text": "x", "attachments": list(files)},
                "language": "en",
                "enqueued": now - age,
            }

        queue = [
            waiting(
                "chat", QUEUED_SEND_SECONDS + 60
            ),  # Dropped, like a send its backend refuses.
            waiting("chat", QUEUED_SEND_SECONDS - 60),
            waiting(
                "chat", QUEUED_SEND_SECONDS * 3, files=()
            ),  # Without files it never expires,
            waiting("generate", QUEUED_SEND_SECONDS * 3),  # nor does other work.
        ]
        with gateway.accounts.db() as db:
            self.assertEqual(gateway._prune_queue(db, queue, now), queue[1:])
        with gateway.accounts.db() as db:
            self.assertEqual(
                [entry["body"]["id"] for entry in gateway._read_list(db, DROPPED_KEY)],
                ["a" * 32],
            )

    def test_an_expired_queued_send_shows_as_not_sent_with_files_deleted_since(self):
        from goodmorning.security.briefing_gateway import QUEUED_SEND_SECONDS

        self.fixture.permanent()
        status, entry = self.request_upload()
        self.assertEqual(status, 201)
        gateway = self.fixture.gateway
        with gateway.accounts.db() as db:  # Someone else's work holds the slot.
            gateway._take_slot(
                db,
                {
                    "user": self.fixture.other,
                    "host": "gm.example.test",
                    "job": "9" * 32,
                },
            )
        chat = "c" * 32
        with patch.object(gateway, "pump_queue", lambda: None):
            status, _, raw = self.fixture.request(
                "/api/chats",
                {
                    "id": chat,
                    "mode": "secretary",
                    "text": "File my notes",
                    "attachments": [entry["id"]],
                },
            )
        self.assertEqual((status, json.loads(raw)["queued"]), (202, True), raw)
        later = time.time() + QUEUED_SEND_SECONDS + 60
        with gateway.accounts.db() as db:
            self.assertEqual(
                gateway._prune_queue(db, gateway._read_queue(db), later), []
            )
        # The upload expires before its backend hears of the drop.
        self.app.chats.uploads.expire(now=time.time() + 31 * 24 * 3600)
        gateway.report_dropped()
        unsent = self.app.chats.status(chat)["messages"][-1]
        self.assertEqual(
            (unsent["kind"], unsent["reason"], unsent["text"], unsent["attachments"]),
            (
                "undelivered",
                "expired",
                "File my notes",
                [{"id": entry["id"], "name": "notes.txt", "size": 16, "removed": True}],
            ),
        )
        with gateway.accounts.db() as db:
            self.assertEqual(gateway._read_list(db, DROPPED_KEY), [])
        # Browsers can't reach the gateway's own route.
        status, _, _ = self.fixture.request(
            "/api/chats/" + chat + "/dropped",
            {"id": "d" * 32, "text": "Forged", "reason": "refused", "created": 1.0},
        )
        self.assertEqual(status, 403)

    def test_the_largest_valid_dropped_message_notice_reaches_its_backend(self):
        from goodmorning.web.briefing_chat import DROPPED_BODY_BYTES

        chat = "c" * 32
        # JSON's longest form of a character, everywhere a notice has words.
        notice = {
            "id": chat,
            "mode": "secretary",
            "text": "\x01" * 8000,
            "reason": "expired",
            "created": time.time(),
            "attachments": [
                {"id": format(index, "032x"), "name": "\x01" * 240, "size": 1}
                for index in range(100)
            ],
        }
        raw = json.dumps(notice, ensure_ascii=False).encode()
        self.assertGreater(len(raw), 20000)
        path = "/api/chats/" + chat + "/dropped"
        status, _, data = self.fixture.gateway.proxy(
            self.fixture.id, "gm.example.test", path, "POST", raw, {}, internal=True
        )
        self.assertEqual((status, json.loads(data)), (200, {"chat": chat}), data)
        self.assertEqual(
            len(self.app.chats.status(chat)["messages"][-1]["attachments"]), 100
        )
        status, _, _ = self.fixture.gateway.proxy(
            self.fixture.id,
            "gm.example.test",
            path,
            "POST",
            raw + b" " * DROPPED_BODY_BYTES,
            {},
            internal=True,
        )
        self.assertEqual(status, 400)

    def test_a_failed_attachment_check_keeps_its_status(self):
        self.fixture.permanent()
        status, entry = self.request_upload()
        self.assertEqual(status, 201)
        proxy = self.fixture.gateway.proxy

        def unavailable(user, host, path, *args, **kwargs):
            if path.startswith("/api/chat-uploads-check"):
                return (
                    503,
                    {"Content-Type": "application/json"},
                    b'{"error":"The secretary is unavailable."}',
                )
            return proxy(user, host, path, *args, **kwargs)

        with patch.object(self.fixture.gateway, "proxy", side_effect=unavailable):
            status, _, raw = self.fixture.request(
                "/api/chats",
                {
                    "id": "a" * 32,
                    "mode": "secretary",
                    "text": "Read",
                    "attachments": [entry["id"]],
                },
            )
        # Nothing is known to be missing, so the browser isn't told to attach the file again.
        self.assertEqual(status, 503, raw)
        self.assertNotIn("no longer available", raw.decode())

    def test_authentication_origin_csrf_size_and_filename_boundaries(self):
        self.assertEqual(self.request_upload()[0], 403)
        session = self.fixture.login()
        self.fixture.csrf = session["csrf"]
        self.assertEqual(self.request_upload()[0], 403)
        self.fixture.cookie = None
        self.fixture.permanent()
        for headers in (
            {"Origin": "https://evil.test"},
            {"X-Briefing-CSRF": "wrong"},
            {"Cookie": ""},
            {"Host": "evil.test"},
        ):
            self.assertEqual(self.request_upload(headers=headers)[0], 403)
        self.assertEqual(
            self.request_upload(
                b"", headers={"Content-Length": str(MAX_UPLOAD_BYTES + 1)}
            )[0],
            413,
        )
        self.assertEqual(self.request_upload(name="../private.txt")[0], 400)
        self.assertEqual(list(self.app.chats.uploads.directory.iterdir()), [])
        self.assertEqual(self.fixture.request("/api/chat-uploads/" + "f" * 32)[0], 403)

    def test_image_reads_are_authenticated_private_and_account_scoped(self):
        path = "/api/chat-uploads/" + "f" * 32 + "/image"
        self.assertEqual(self.fixture.request(path)[0], 401)
        self.fixture.permanent()
        # Image reads have their own bounded response limit, not the JSON limit.
        data = b"\x89PNG\r\n\x1a\n" + b"x" * 4_000_000
        status, entry = self.request_upload(data, name="private.png")
        self.assertEqual(status, 201)
        self.assertEqual(entry["mime"], "image/png")
        status, headers, raw = self.fixture.request(path)
        self.assertEqual(status, 200)
        self.assertEqual(raw, data)
        self.assertEqual(headers["Content-Type"], "image/png")
        self.assertEqual(headers["Cache-Control"], "no-store")
        self.assertEqual(headers["X-Content-Type-Options"], "nosniff")
        self.assertEqual(
            self.fixture.request("/api/chat-uploads/" + "a" * 32 + "/image")[0], 404
        )
        other = self.fixture.root / "other"
        other.mkdir()
        with self.assertRaises(ValueError):
            Uploads(other).image(entry["id"])
        self.request_upload(b"<svg></svg>", identifier="b" * 32, name="active.svg")
        self.assertEqual(
            self.fixture.request("/api/chat-uploads/" + "b" * 32 + "/image")[0], 404
        )
        cookie = self.fixture.cookie
        self.fixture.cookie = None
        self.assertEqual(self.fixture.request(path)[0], 401)
        self.fixture.cookie = cookie
        self.assertIn(
            "img-src 'self' blob:",
            self.fixture.request("/chat")[1]["Content-Security-Policy"],
        )
        self.assertNotIn(
            "blob:", self.fixture.request("/gm")[1]["Content-Security-Policy"]
        )  # Setup page: no quick chat.
        for page in ("/chat", "/gm"):
            # Desk icons are data: URIs inside the stylesheets on every page; scripts and styles stay same-origin.
            policy = self.fixture.request(page)[1]["Content-Security-Policy"]
            self.assertRegex(policy, r"img-src 'self'( blob:)? data:;")
            self.assertIn("script-src 'self';", policy)
            self.assertIn("style-src 'self';", policy)
        (self.runtime / "profile.md").write_text(
            "secretary_language: English\ncity: London\ntimezone: Europe/London\nnews_country: GB\n"
        )
        status, headers, page = self.fixture.request("/schedule")
        self.assertEqual(status, 200)
        self.assertIn(
            b'id="quick-chat"', page
        )  # Its unsent image previews are local blob: images too.
        self.assertIn("img-src 'self' blob:", headers["Content-Security-Policy"])

    def test_fifty_megabytes_cross_gateway_and_backend_without_whole_file_buffer(self):
        self.fixture.permanent()
        data = RepeatedBytes(MAX_UPLOAD_BYTES)
        status, entry = self.request_upload(
            data, headers={"Content-Length": str(MAX_UPLOAD_BYTES)}
        )
        self.assertEqual(status, 201)
        self.assertEqual(entry["size"], MAX_UPLOAD_BYTES)
        self.assertLessEqual(data.largest_read, 65536)

    def test_backend_also_rejects_oversize_and_foreign_upload_ids(self):
        self.fixture.permanent()
        headers = {
            "Authorization": "Bearer " + self.fixture.key,
            "X-GoodMorning-Origin": "https://gm.example.test",
            "Content-Type": "application/octet-stream",
            "Content-Length": str(MAX_UPLOAD_BYTES + 1),
        }
        with self.assertRaises(HTTPError) as error:
            self.fixture.opener.open(
                Request(
                    f"http://127.0.0.1:{self.backend.server_port}/api/chat-uploads/"
                    + "f" * 32
                    + "?name=notes.txt",
                    data=b"",
                    headers=headers,
                ),
                timeout=3,
            )
        self.assertEqual(error.exception.code, 413)
        error.exception.close()
        self.assertEqual(
            self.fixture.request(
                "/api/chats",
                {
                    "id": "a" * 32,
                    "mode": "secretary",
                    "text": "Read",
                    "attachments": ["f" * 32],
                },
            )[0],
            400,
        )
        self.assertEqual(self.chamber.calls, [])


if __name__ == "__main__":
    unittest.main()
