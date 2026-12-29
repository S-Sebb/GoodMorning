"""Public request boundaries and private account routing with synthetic data."""

import hashlib
import html
import json
import re
import sys
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from support import GatewayFixture, ImmediateThread, MockChamber

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.security.briefing_accounts import COOKIE, REMEMBER_SECONDS
from goodmorning.security.briefing_gateway import Gateway
from goodmorning.web import color_schemes as colors
from goodmorning.web.generation_clock import REQUESTED_AT


class GatewayTests(GatewayFixture):
    def test_single_host_serves_all_tabs_and_rejects_removed_hosts(self):
        single = Gateway(self.store, {"gm.example.test": "gm"}, testing=True)
        self.gateway.hosts = single.hosts
        self.gateway.language_domain = single.language_domain
        self.permanent()
        for path, expected in (
            ("/", "/gm"),
            ("/gm", "/gm"),
            ("/gn", "/gn"),
            ("/chat", "/chat"),
            ("/schedule?week=-3", "/schedule?week=-3"),
            ("/api/schedule?week=3", "/api/schedule?week=3"),
            ("/chat?id=" + "a" * 32, "/chat?id=" + "a" * 32),
        ):
            self.assertEqual(self.request(path)[0], 200)
            self.assertEqual(self.received[-1][0], expected)
        for host in ("gn.example.test", "sec.example.test"):
            self.assertEqual(self.request("/chat", headers={"Host": host})[0], 403)

    def test_old_briefing_addresses_redirect_permanently_to_clean_ones(self):
        for signed_in in (False, True):
            if signed_in:
                self.permanent()
            for old, clean in (
                ("/gm.html", "/gm"),
                ("/gn.html?section=news", "/gn?section=news"),
                ("/d/2026-10-11/gm.html", "/d/2026-10-11/gm"),
                ("/offline/gn.html", "/offline/gn"),
            ):
                with self.subTest(old=old, signed_in=signed_in):
                    status, headers, body = self.request(old)
                    self.assertEqual(
                        (status, headers["Location"], body), (308, clean, b"")
                    )
        self.assertEqual(self.received, [])
        for path in (
            "/index.html",
            "/schedule.html",
            "/x/gm.html",
            "/d/2026-10-11/gm.json.html",
        ):
            self.assertNotEqual(self.request(path)[0], 308, path)

    def test_every_public_asset_is_served_without_login_or_account_proxy(self):
        from goodmorning.paths import WEB_ASSETS
        from goodmorning.web.briefing_resources import Resources

        viewer = Resources(WEB_ASSETS)
        for name, path in viewer.urls.items():
            with self.subTest(asset=name):
                self.assertEqual(self.gateway.icons.urls[name], path)
                status, headers, body = self.request(path)
                self.assertEqual(status, 200)
                self.assertEqual(
                    headers["Content-Type"].split(";")[0], viewer.paths[path].mime
                )
                self.assertEqual(body, viewer.paths[path].data)
                self.assertIn("immutable", headers["Cache-Control"])
                self.assertNotIn("Set-Cookie", headers)
                if name.endswith(".css"):
                    for url in re.findall(r"url\([\"\']?([^\"\')]+)", body.decode()):
                        if not url.startswith("data:"):  # Embedded desk icons.
                            self.assertIn(url.split("#")[0], self.gateway.icons.paths)
        self.assertEqual(self.received, [])
        self.assertEqual(self.request("/api/chats")[0], 401)

    def test_offline_copy_has_no_session_token_and_names_its_account(self):
        status, headers, _ = self.request("/offline/gm")
        self.assertEqual((status, headers["Location"]), (302, "/login"))
        self.assertNotIn("X-GoodMorning-Owner", headers)
        self.permanent()
        status, headers, body = self.request("/offline/gm")
        self.assertEqual(status, 200)
        self.assertEqual(self.received[-1][0], "/offline/gm")
        self.assertNotIn(self.csrf.encode(), body)
        for control in (
            b'id="sign-out"',
            b'id="language-form"',
            b'rel="manifest"',
            b"/app.js",
        ):
            self.assertNotIn(control, body)
        self.assertEqual(headers["Cache-Control"], "no-store")
        owner = headers["X-GoodMorning-Owner"]
        # An unchanged copy is not sent again, and the browser's own condition never reaches the backend.
        status, headers, body = self.request(
            "/offline/gm", headers={"If-None-Match": headers["ETag"]}
        )
        self.assertEqual(
            (status, body, headers["X-GoodMorning-Owner"]), (304, b"", owner)
        )
        self.assertNotIn("if-none-match", {key.lower() for key in self.received[-1][1]})
        registry = json.loads((self.root / "backends.json").read_text())
        registry[self.other] = registry[self.id]
        (self.root / "backends.json").write_text(json.dumps(registry))
        token, _ = self.store.anonymous("gm.example.test")
        pre = self.store.session(token, "gm.example.test")
        token, _, _ = self.store.login(
            "bob", "temporary-bob-secret1", "gm.example.test", "192.0.2.2", pre
        )
        status, headers, _ = self.request(
            "/offline/gn", headers={"Cookie": COOKIE + "=" + token}
        )
        self.assertEqual(
            (status, headers["Location"]), (302, "/password")
        )  # Not before the temporary password is replaced.
        token, _ = self.store.change_password(
            self.store.session(token, "gm.example.test"),
            "temporary-bob-secret1",
            "permanent-bob-secret1",
            "192.0.2.2",
        )
        self.cookie = COOKIE + "=" + token
        status, headers, _ = self.request("/offline/gn")
        self.assertEqual(status, 200)
        self.assertNotEqual(headers["X-GoodMorning-Owner"], owner)

    def test_generation_clock_is_trusted_and_client_headers_are_not_forwarded(self):
        header = {"X-GoodMorning-Requested-At": "123"}
        self.gateway.proxy(
            self.id, "gm.example.test", "/api/generate", "POST", b"{}", header
        )
        self.assertNotIn(
            "x-goodmorning-requested-at", {k.lower() for k in self.received[-1][1]}
        )
        token = REQUESTED_AT.set(456)
        try:
            self.gateway.proxy(
                self.id, "gm.example.test", "/api/generate", "POST", b"{}", header
            )
        finally:
            REQUESTED_AT.reset(token)
        normalized = {k.lower(): v for k, v in self.received[-1][1].items()}
        self.assertEqual(normalized["x-goodmorning-requested-at"], "456")
        # A queued chat message's backend learns when it reached the gateway, too.
        token = REQUESTED_AT.set(789)
        try:
            for path in ("/api/chats", "/api/chats/" + "a" * 32 + "/messages"):
                self.gateway.proxy(self.id, "gm.example.test", path, "POST", b"{}", {})
                normalized = {k.lower(): v for k, v in self.received[-1][1].items()}
                self.assertEqual(normalized["x-goodmorning-requested-at"], "789")
        finally:
            REQUESTED_AT.reset(token)

    def test_queued_generation_retains_arrival_time_not_later_dispatch_time(self):
        first = {
            "user": self.id,
            "host": "gm.example.test",
            "chat": "a" * 32,
            "request": "a" * 32,
        }
        with self.store.db() as db:
            db.execute(
                "INSERT INTO metadata VALUES (?,?)",
                ("generation", json.dumps(first, separators=(",", ":"))),
            )
        observed = []

        def proxy(user, host, path, method, raw, headers):
            if path.startswith("/api/edition/"):
                return 200, {}, b'{"job":null}'
            if method == "GET":
                return 200, {}, b'{"state":"running"}'
            observed.append(REQUESTED_AT.get())
            return 202, {}, json.dumps({"job": "b" * 32}).encode()

        with (
            patch.object(self.gateway, "proxy", side_effect=proxy),
            patch("goodmorning.security.briefing_gateway.time.time", return_value=1000),
        ):
            status, _, _ = self.gateway.generate(
                self.other,
                "gm.example.test",
                json.dumps({"date": "2026-10-13", "kind": "gm"}).encode(),
                {},
            )
            self.assertEqual(status, 202)
            self.assertEqual(observed, [])
        with (
            patch.object(self.gateway, "proxy", side_effect=proxy),
            patch("goodmorning.security.briefing_gateway.time.time", return_value=1100),
        ):
            self.gateway.clear_ticket(first)
            self.gateway.pump_queue()
        self.assertEqual(observed, [1000])
        self.assertIsNone(REQUESTED_AT.get())

    def test_orphan_generation_receipt_releases_stopped_job_without_replay(self):
        candidate = {
            "user": self.id,
            "host": "gm.example.test",
            "date": "2026-10-15",
            "kind": "gm",
        }
        self.gateway._reserve_or_queue("generate", candidate, "/api/generate", {}, "en")

        def proxy(user, host, path, method, raw, headers):
            self.assertEqual(method, "GET")
            return (
                200,
                {},
                json.dumps(
                    {"job": "a" * 32} if "/edition/" in path else {"state": "stopped"}
                ).encode(),
            )

        with patch.object(self.gateway, "proxy", side_effect=proxy):
            self.gateway.pump_queue()
        self.assertIsNone(self.gateway.ticket())

    def test_lost_generation_response_reconciles_matching_receipt_only(self):
        candidate = {
            "user": self.id,
            "host": "gm.example.test",
            "date": "2026-10-15",
            "kind": "gm",
            "request": "b" * 32,
        }
        self.gateway._reserve_or_queue(
            "regenerate", candidate, "/api/regenerate", {}, "en"
        )
        with patch.object(self.gateway, "proxy", side_effect=TimeoutError):  # noqa: SIM117
            with self.assertRaises(TimeoutError):
                self.gateway.dispatch_generation(
                    candidate, "/api/regenerate", b"{}", {}
                )
        for receipt in (
            {"job": None},
            {"job": "a" * 32, "regeneration_request": "c" * 32},
            {"job": 123},
        ):
            with patch.object(
                self.gateway,
                "proxy",
                return_value=(200, {}, json.dumps(receipt).encode()),
            ):
                self.gateway.reconcile_ticket()
            self.assertEqual(self.gateway.ticket(), candidate)
        with patch.object(
            self.gateway,
            "proxy",
            side_effect=[
                (
                    200,
                    {},
                    json.dumps(
                        {"job": "a" * 32, "regeneration_request": "b" * 32}
                    ).encode(),
                ),
                (200, {}, b'{"state":"running"}'),
            ],
        ):
            self.gateway.reconcile_ticket()
        self.assertEqual(self.gateway.ticket()["job"], "a" * 32)

    def test_generation_reconciliation_cannot_release_inflight_post(self):
        candidate = {
            "user": self.id,
            "host": "gm.example.test",
            "date": "2026-10-15",
            "kind": "gm",
        }
        self.gateway._reserve_or_queue("generate", candidate, "/api/generate", {}, "en")

        def proxy(user, host, path, method, raw, headers):
            self.assertEqual(method, "POST")
            self.gateway.reconcile_ticket()
            self.assertEqual(self.gateway.ticket(), candidate)
            return 202, {}, json.dumps({"job": "a" * 32}).encode()

        with patch.object(self.gateway, "proxy", side_effect=proxy):
            self.gateway.dispatch_generation(candidate, "/api/generate", b"{}", {})
        self.assertEqual(self.gateway.ticket()["job"], "a" * 32)

    def test_receipt_lookup_race_cannot_release_a_newly_inflight_post(self):
        candidate = {
            "user": self.id,
            "host": "gm.example.test",
            "date": "2026-10-15",
            "kind": "gm",
        }
        self.gateway._reserve_or_queue("generate", candidate, "/api/generate", {}, "en")
        reading, release = threading.Event(), threading.Event()

        def proxy(*args):
            reading.set()
            self.assertTrue(release.wait(3))
            return 200, {}, json.dumps({"job": "a" * 32}).encode()

        with patch.object(self.gateway, "proxy", side_effect=proxy):
            worker = threading.Thread(target=self.gateway.reconcile_ticket)
            worker.start()
            try:
                self.assertTrue(reading.wait(3))
                with self.gateway.generation_lock:
                    self.gateway.generation_inflight.add(
                        json.dumps(candidate, separators=(",", ":"))
                    )
            finally:
                release.set()
                worker.join(3)
        self.assertFalse(worker.is_alive())
        self.assertEqual(self.gateway.ticket(), candidate)

    def test_ready_without_generation_job_releases_slot_for_next_waiter(self):
        candidate = {
            "user": self.id,
            "host": "gm.example.test",
            "date": "2026-10-15",
            "kind": "gm",
        }
        self.gateway._reserve_or_queue("generate", candidate, "/api/generate", {}, "en")
        with patch.object(
            self.gateway, "proxy", return_value=(200, {}, b'{"ready":true}')
        ):
            self.gateway.dispatch_generation(candidate, "/api/generate", b"{}", {})
        self.assertIsNone(self.gateway.ticket())

    def test_same_active_chat_request_never_dispatches_an_interrupt(self):
        body = {"id": "a" * 32, "mode": "secretary", "text": "Synthetic request"}
        with patch.object(
            self.gateway,
            "proxy",
            side_effect=lambda *args: (
                (202, {}, b'{"accepted":true}')
                if args[3] == "POST"
                else (200, {}, b'{"state":"running"}')
            ),
        ) as calls:
            for _ in range(3):
                self.gateway.chat_message(
                    self.id,
                    "gm.example.test",
                    "/api/chats",
                    json.dumps(body).encode(),
                    {},
                )
        self.assertEqual(
            sum(call.args[3] == "POST" for call in calls.call_args_list), 1
        )

    def test_ambiguous_generation_response_keeps_reservation(self):
        candidate = {
            "user": self.id,
            "host": "gm.example.test",
            "date": "2026-10-15",
            "kind": "gm",
        }
        for status, raw in (
            (200, b"not json"),
            (202, b"[]"),
            (302, b"{}"),
            (503, b"{}"),
        ):
            with self.subTest(status=status, raw=raw):
                self.gateway.clear_ticket(candidate)
                self.gateway._reserve_or_queue(
                    "generate", candidate, "/api/generate", {}, "en"
                )
                with patch.object(
                    self.gateway, "proxy", return_value=(status, {}, raw)
                ):
                    self.gateway.dispatch_generation(
                        candidate, "/api/generate", b"{}", {}
                    )
                self.assertEqual(self.gateway.ticket(), candidate)

    def test_accepted_requests_do_not_expire_or_reappear_after_reload(self):
        active = self.preflight_ticket()
        candidate = {
            "user": self.other,
            "host": "gm.example.test",
            "chat": "b" * 32,
            "request": "b" * 32,
            "dispatching": True,
        }
        body = {
            "id": "b" * 32,
            "mode": "secretary",
            "text": "Synthetic durable request",
        }
        self.gateway._reserve_or_queue(
            "chat", candidate, "/api/chats", body, "en", enqueued=1
        )
        reopened = Gateway(self.store, self.gateway.hosts, testing=True)
        with patch.object(
            reopened, "proxy", return_value=(200, {}, b'{"state":"running"}')
        ):
            self.assertEqual(reopened.queue_status(self.other)["depth"], 1)
        reopened.clear_ticket(active)

        def proxy(user, host, path, method, raw, headers):
            return (
                (202, {}, b'{"accepted":true}')
                if method == "POST"
                else (200, {}, b'{"state":"running"}')
            )

        with patch.object(reopened, "proxy", side_effect=proxy) as calls:
            reopened.pump_queue()
            reopened.chat_message(
                self.other,
                candidate["host"],
                "/api/chats",
                json.dumps(body).encode(),
                {},
            )
            self.assertEqual(
                sum(call.args[3] == "POST" for call in calls.call_args_list), 1
            )
            self.assertEqual(reopened.queue_status(self.other)["depth"], 0)

    def test_unprovisioned_login_gets_localized_setup_page_and_account_controls(self):
        self.permanent()
        (self.root / "backends.json").write_text("{}")
        for language, heading in (
            ("en", "Secretary setup pending"),
            ("zh-CN", "秘书服务尚未完成配置"),
        ):
            self.store.website_language(self.id, language)
            for path in ("/", "/gm", "/gn", "/chat", "/schedule", "/d/2026-10-11/gm"):
                status, headers, data = self.request(path)
                self.assertEqual(status, 503)
                self.assertTrue(headers["Content-Type"].startswith("text/html"))
                self.assertEqual(headers["Cache-Control"], "no-store")
                self.assertEqual(headers["Content-Language"], language)
                self.assertIn(heading, data.decode())
                self.assertIn(b'id="sign-out"', data)
                self.assertIn(b'href="/password"', data)
                self.assertIn(b'id="language-form"', data)
                self.assertNotIn(self.id.encode(), data)
                self.assertNotIn(self.key.encode(), data)
        self.assertEqual(self.received, [])
        status, headers, data = self.request("/api/day")
        self.assertEqual(status, 503)
        self.assertEqual(headers["Content-Type"], "application/json")
        self.assertIn("管理员", json.loads(data)["error"])
        self.assertEqual(self.request("/password")[0], 200)
        self.assertEqual(self.request("/api/auth/logout", {})[0], 200)

    def test_unprovisioned_mutations_do_not_reserve_or_queue_work(self):
        self.permanent()
        (self.root / "backends.json").write_text("{}")
        for path, body in (
            ("/api/generate", {"date": "2026-10-11", "kind": "gm"}),
            ("/api/chats", {"mode": "secretary", "text": "Synthetic request"}),
            ("/api/jobs/" + "a" * 32 + "/recover", {"id": "b" * 32}),
        ):
            self.assertEqual(self.request(path, body)[0], 503)
        with self.store.db() as db:
            self.assertEqual(
                db.execute(
                    "SELECT COUNT(*) FROM metadata WHERE key IN ('generation','generation_queue','generation_waiting')"
                ).fetchone()[0],
                0,
            )
        self.assertEqual(self.received, [])

    def test_backend_failure_returns_safe_html_but_apis_keep_json(self):
        self.permanent()
        private = "synthetic-private-path-and-secret"
        with patch.object(self.gateway, "proxy", side_effect=RuntimeError(private)):
            with self.assertLogs(
                "goodmorning.security.briefing_gateway", level="WARNING"
            ) as logs:
                status, headers, data = self.request("/chat?id=" + "a" * 32)
            self.assertEqual(status, 503)
            self.assertTrue(headers["Content-Type"].startswith("text/html"))
            self.assertIn(b"Secretary temporarily unavailable", data)
            self.assertNotIn(private.encode(), data)
            self.assertNotIn(private, " ".join(logs.output))
            self.assertIn("RuntimeError", " ".join(logs.output))
            with self.assertLogs(
                "goodmorning.security.briefing_gateway", level="WARNING"
            ):
                status, headers, data = self.request("/api/day")
            self.assertEqual(status, 503)
            self.assertEqual(headers["Content-Type"], "application/json")
            self.assertNotIn(private.encode(), data)
        with patch.object(
            self.gateway,
            "proxy",
            return_value=(
                503,
                {"Content-Type": "application/json"},
                b'{"error":"private"}',
            ),
        ):
            self.assertIn(b"Secretary temporarily unavailable", self.request("/")[2])

    def test_malformed_backend_is_not_reported_as_unprovisioned(self):
        self.permanent()
        for registry in ({self.id: {"port": self.backend.server_port}}, []):
            (self.root / "backends.json").write_text(json.dumps(registry))
            with self.assertLogs(
                "goodmorning.security.briefing_gateway", level="WARNING"
            ):
                data = self.request("/")[2]
            self.assertIn(b"Secretary temporarily unavailable", data)
            self.assertNotIn(b"Secretary setup pending", data)

    def test_recovery_uses_global_reservation_and_never_replays_duplicate(self):
        job = "a" * 32
        path = "/api/jobs/" + job + "/recover"
        raw = json.dumps({"id": "b" * 32}).encode()
        with patch.object(
            self.gateway,
            "proxy",
            return_value=(202, {}, json.dumps({"job": job}).encode()),
        ) as proxy:
            self.assertEqual(
                self.gateway.recover(self.id, "gm.example.test", path, raw, {})[0], 202
            )
            self.assertEqual(self.gateway.ticket()["user"], self.id)
            self.assertEqual(
                self.gateway.recover(self.id, "gm.example.test", path, raw, {})[0], 202
            )
            self.assertEqual(
                sum(call.args[3] == "POST" for call in proxy.call_args_list), 1
            )
            status, _, data = self.gateway.recover(
                self.other, "gm.example.test", path, raw, {}
            )
            self.assertEqual(status, 202)
            queued = json.loads(data)
            self.assertTrue(queued.get("queued"))
            self.assertEqual(queued.get("position"), 1)
            self.assertEqual(self.gateway.ticket()["user"], self.id)
            self.assertEqual(
                sum(call.args[3] == "POST" for call in proxy.call_args_list), 1
            )
            status = self.gateway.queue_status(self.other)
            self.assertEqual(len(status["queue"]), 1)
            self.assertEqual(status["queue"][0]["job"], job)
        with patch.object(
            self.gateway,
            "proxy",
            return_value=(
                200,
                {},
                b'{"state":"waiting","recovery":"Refresh task list","recovery_action":"refresh"}',
            ),
        ):
            self.assertEqual(
                self.gateway.recover(
                    self.id,
                    "gm.example.test",
                    path,
                    json.dumps({"id": "c" * 32}).encode(),
                    {},
                )[0],
                200,
            )
        self.assertEqual(self.gateway.ticket()["request"], "c" * 32)

        def rejected(*args):
            return (
                (400, {}, b'{"error":"Feedback requires reconciliation"}')
                if args[3] == "POST"
                else (
                    200,
                    {},
                    b'{"state":"waiting","recovery":"Refresh task list","recovery_action":"refresh"}',
                )
            )

        with patch.object(self.gateway, "proxy", side_effect=rejected):
            self.assertEqual(
                self.gateway.recover(
                    self.id,
                    "gm.example.test",
                    path,
                    json.dumps({"id": "d" * 32}).encode(),
                    {},
                )[0],
                400,
            )
        self.assertEqual(self.gateway.ticket()["request"], "c" * 32)

    def test_no_private_route_or_generation_before_login(self):
        for path in ("/", "/d/2026-10-11/gm.json", "/media/" + ("a" * 64) + ".webp"):
            self.assertEqual(self.request(path)[0], 302)
        self.assertEqual(self.request("/api/jobs/" + ("a" * 32))[0], 401)
        self.assertEqual(
            self.request("/api/generate", {"date": "2026-10-11", "kind": "gm"})[0], 403
        )
        self.assertEqual(
            self.request(
                "/api/regenerate",
                {
                    "date": "2026-10-11",
                    "kind": "gm",
                    "id": "b" * 32,
                    "previous": "a" * 32,
                },
            )[0],
            403,
        )
        self.assertEqual(self.received, [])

    def test_regeneration_reserves_global_slot_and_retries_do_not_dispatch_twice(self):
        old = "a" * 32
        new = "c" * 32
        request = "b" * 32
        body = {"date": "2026-10-11", "kind": "gm", "id": request, "previous": old}
        editions = {self.id: {"job": old}, self.other: {"job": old}}

        def proxy(user, host, path, method, raw, headers):
            if path.startswith("/api/edition/"):
                return 200, {}, json.dumps(editions[user]).encode()
            if method == "GET":
                return 200, {}, b'{"state":"running"}'
            self.assertEqual(path, "/api/regenerate")
            self.assertEqual(json.loads(raw), body)
            editions[user] = {"job": new, "regeneration_request": request}
            return 202, {}, json.dumps({"job": new}).encode()

        with patch.object(self.gateway, "proxy", side_effect=proxy) as forwarded:
            raw = json.dumps(body).encode()
            self.assertEqual(
                self.gateway.generate(
                    self.id, "gm.example.test", raw, {}, regenerate=True
                )[0],
                202,
            )
            self.assertEqual(self.gateway.ticket()["job"], new)
            self.assertEqual(
                self.gateway.generate(
                    self.id, "gm.example.test", raw, {}, regenerate=True
                )[0],
                202,
            )
            self.assertEqual(
                sum(call.args[3] == "POST" for call in forwarded.call_args_list), 1
            )
            _, _, data = self.gateway.generate(
                self.other, "gm.example.test", raw, {}, regenerate=True
            )
            self.assertTrue(json.loads(data)["queued"])
            queue = self.gateway.queue_status(self.other)
            self.assertEqual(
                queue["queue"][0],
                {
                    "work": "regenerate",
                    "date": "2026-10-11",
                    "edition": "gm",
                    "previous": old,
                    "position": 1,
                },
            )
            self.assertEqual(self.gateway.queue_status(self.id)["queue"], [])
            self.assertEqual(
                sum(call.args[3] == "POST" for call in forwarded.call_args_list), 1
            )
            self.gateway.clear_ticket(self.gateway.ticket())
            self.gateway.pump_queue()
            self.assertEqual(
                sum(call.args[3] == "POST" for call in forwarded.call_args_list), 2
            )
            self.assertEqual(self.gateway.ticket()["user"], self.other)
            self.assertEqual(self.gateway.ticket()["job"], new)

    def test_every_host_shows_the_same_app_icon_without_exposing_private_routes(self):
        self.gateway.hosts["sec.example.test"] = "sec"
        for host in ("gm.example.test", "gn.example.test", "sec.example.test"):
            status, _, page = self.request("/login", headers={"Host": host})
            self.assertEqual(status, 200)
            links = re.findall(rb'<link rel="icon"[^>]+href="([^"]+)"', page)
            self.assertEqual(
                [link.rsplit(b"/", 1)[1] for link in links], [b"app-32.png"]
            )
            for link in links:
                path = link.decode()
                status, headers, data = self.request(path, headers={"Host": host})
                self.assertEqual(status, 200)
                self.assertIn("immutable", headers["Cache-Control"])
                self.assertEqual(headers["Content-Type"], "image/png")
                self.assertTrue(data.startswith(b"\x89PNG\r\n\x1a\n"))
                self.assertEqual(
                    self.request(
                        path, headers={"Host": host, "If-None-Match": headers["ETag"]}
                    )[0],
                    304,
                )
                self.assertEqual(
                    self.request(path, headers={"Host": host}, method="HEAD")[2], b""
                )
        self.assertEqual(self.received, [])
        self.assertEqual(self.request("/icons/../accounts.sqlite")[0], 302)
        self.assertEqual(
            self.request("/icons/app-32.png", headers={"Host": "evil.test"})[0], 403
        )

    def test_android_app_links_manifest_and_last_page(self):
        status, headers, body = self.request("/.well-known/assetlinks.json")
        self.assertEqual((status, headers["Content-Type"]), (200, "application/json"))
        target = json.loads(body)[0]["target"]
        self.assertEqual(target["package_name"], "me.love765.goodmorning")
        self.assertRegex(
            target["sha256_cert_fingerprints"][0], "^([0-9A-F]{2}:){31}[0-9A-F]{2}$"
        )
        # Opened from the app, the browser holds back the SameSite=Strict cookie; one same-site step sends it.
        status, headers, page = self.request("/app?next=%2Fschedule%3Fview%3Dday")
        target = html.unescape(
            re.search(rb'http-equiv="refresh" content="0;url=([^"]+)"', page)[
                1
            ].decode()
        )
        self.assertEqual(
            (status, headers["Content-Type"], target),
            (200, "text/html; charset=utf-8", "/app?next=%2Fschedule%3Fview%3Dday&b=1"),
        )
        self.assertEqual(self.request(target)[1]["Location"], "/login")
        # The app's build travels with its launch, so the page can offer the app's own updates.
        self.assertEqual(
            self.request("/app?app=5")[1]["Set-Cookie"],
            "GoodMorningApp=5; Path=/; Secure; SameSite=Lax; Max-Age=31536000",
        )
        self.assertNotIn("Set-Cookie", self.request("/app?app=evil")[1])
        from goodmorning.security import app_release

        with patch.object(
            app_release,
            "latest",
            lambda: {
                "code": 5,
                "name": "0.3",
                "apk": "https://github.com/x/GoodMorning.apk",
            },
        ):
            status, headers, body = self.request(
                "/api/app/release", headers={"Cookie": ""}
            )
        self.assertEqual(
            (status, json.loads(body)["code"], headers["Cache-Control"]),
            (200, 5, "public, max-age=300"),
        )
        # People without GitHub access, as in mainland China, download the app from here.
        with patch.object(app_release, "apk", lambda: ("0.3", b"PK apk")):
            status, headers, body = self.request(
                "/app/download", headers={"Cookie": ""}
            )
        self.assertEqual(
            (status, body, headers["Content-Type"], headers["Content-Disposition"]),
            (
                200,
                b"PK apk",
                "application/vnd.android.package-archive",
                'attachment; filename="GoodMorning-0.3.apk"',
            ),
        )
        self.assertEqual(headers["Accept-Ranges"], "bytes")
        etag = headers["ETag"]
        self.assertTrue(etag.startswith('"apk-'))
        # Resumable byte-range requests return 206 with exact slices, If-Range mismatch returns 200,
        # and out-of-range offsets return 416.
        with patch.object(app_release, "apk", lambda: ("0.3", b"PK apk")):
            st_r1, h_r1, b_r1 = self.request(
                "/app/download",
                headers={"Cookie": "", "Range": "bytes=2-4", "If-Range": etag},
            )
            st_r2, h_r2, b_r2 = self.request(
                "/app/download", headers={"Cookie": "", "Range": "bytes=2-"}
            )
            st_mm, h_mm, b_mm = self.request(
                "/app/download",
                headers={"Cookie": "", "Range": "bytes=2-", "If-Range": '"stale"'},
            )
            st_416, h_416, _ = self.request(
                "/app/download", headers={"Cookie": "", "Range": "bytes=99-"}
            )
            st_304, _, b_304 = self.request(
                "/app/download", headers={"Cookie": "", "If-None-Match": etag}
            )
        self.assertEqual(
            (st_r1, b_r1, h_r1["Content-Range"]), (206, b" ap", "bytes 2-4/6")
        )
        self.assertEqual(
            (st_r2, b_r2, h_r2["Content-Range"]), (206, b" apk", "bytes 2-5/6")
        )
        self.assertEqual((st_mm, b_mm), (200, b"PK apk"))
        self.assertEqual((st_416, h_416["Content-Range"]), (416, "bytes */6"))
        self.assertEqual((st_304, b_304), (304, b""))
        saved_apk = dict(app_release._apk)
        try:
            payload = b"PK cached"
            app_release._apk.update(
                name="0.9", code=9, data=payload, etag='"apk-cached"'
            )
            with patch.object(app_release, "apk", lambda: ("0.9", payload)):
                st_c, h_c, b_c = self.request("/app/download", headers={"Cookie": ""})
            self.assertEqual(
                (st_c, b_c, h_c["X-GoodMorning-App-Code"], h_c["ETag"]),
                (200, payload, "9", '"apk-cached"'),
            )
        finally:
            app_release._apk.update(saved_apk)
        with patch.object(app_release, "apk", lambda: None):
            self.assertEqual(
                self.request("/app/download", headers={"Cookie": ""})[0], 503
            )
        self.assertIn(
            b'href="/app/download"', self.request("/login", headers={"Cookie": ""})[2]
        )
        self.permanent()
        _, headers, page = self.request("/chat")
        self.assertIn("manifest-src 'self'", headers["Content-Security-Policy"])
        manifest = re.search(
            rb'<link rel="manifest" href="(/assets/[a-f0-9]{64}/manifest\.webmanifest)">',
            page,
        )[1].decode()
        self.assertRegex(page, rb'<script src="/assets/[a-f0-9]{64}/app\.js" defer>')
        status, headers, body = self.request(manifest)
        self.assertEqual(
            (status, headers["Content-Type"]), (200, "application/manifest+json")
        )
        for icon in json.loads(body)["icons"]:
            self.assertEqual(self.request(icon["src"])[0], 200)
        session = self.cookie
        for saved, expected in (
            (None, "/chat"),
            ("%2Fgm", "/gm"),
            ("%2Fgm.html", "/gm"),
            ("%2Fd%2F2026-10-20%2Fgn.html", "/d/2026-10-20/gn"),
            ("%2F%2Fevil.test", "/chat"),
            ("https%3A%2F%2Fevil.test%2Fchat", "/chat"),
            ("%2Fapi%2Fchats", "/chat"),
        ):
            with self.subTest(saved=saved):
                self.cookie = session + (
                    "; GoodMorningAppPage=" + saved if saved else ""
                )
                status, headers, _ = self.request("/app")
                self.assertEqual((status, headers["Location"]), (302, expected))
        self.cookie = session
        self.assertIn(
            "GoodMorningApp=5;", self.request("/app?app=5&b=1")[1]["Set-Cookie"]
        )
        self.cookie = session + "; GoodMorningAppPage=%2Fgm.html"
        for asked, expected in (
            ("%2Fschedule%3Fview%3Dday%26day%3D2", "/schedule?view=day&day=2"),
            ("%2Fchat%3Fid%3D" + "a" * 32, "/chat?id=" + "a" * 32),
            ("%2Fgn", "/gn"),
            ("%2Fgn.html", "/gn"),
            ("%2Fgm.html%3Fsection%3Dnews", "/gm?section=news"),
            ("%2F%2Fevil.test", "/gm"),
            ("%2Fapi%2Fchats", "/gm"),
            ("%2Fchat%3Fx%3D%0d%0aSet-Cookie", "/gm"),
        ):
            with self.subTest(asked=asked):
                status, headers, _ = self.request("/app?next=" + asked + "&b=1")
                self.assertEqual((status, headers["Location"]), (302, expected))

    def test_notification_choices_belong_to_each_device(self):
        from goodmorning.security import app_link, web_push

        self.assertEqual(self.request("/api/push")[0], 401)
        self.permanent()
        status, headers, body = self.request("/api/push")
        value = json.loads(body)
        self.assertEqual(
            (status, headers["Cache-Control"], value["devices"], value["links"]),
            (200, "no-store", [], []),
        )
        self.assertEqual(len(web_push.unb64(value["publicKey"])), 65)
        # Signed in, each job has its own pop-up: Appearance and Notifications for this device, Phones and Account for the owner.
        _, page = self.request("/chat")[1:]
        menus = {
            key: re.search(
                rb'<details class="menu" id="' + key + rb'-menu">.*?</details>',
                page,
                re.DOTALL,
            )[0]
            for key in (b"prefs", b"notify", b"phones", b"account")
        }
        self.assertIn(b'id="color-scheme-form"', menus[b"prefs"])
        self.assertRegex(menus[b"notify"], rb'<form id="notification-form"[^>]*hidden')
        self.assertIn(b'id="notification-devices"', menus[b"notify"])
        self.assertIn(b'id="app-link-form"', menus[b"phones"])
        self.assertNotIn(
            b"/app/download", menus[b"phones"]
        )  # On the briefing pages' app card (#422).
        for part in (b'id="language-form"', b'id="avatar-settings"', b'id="sign-out"'):
            self.assertIn(part, menus[b"account"])
        self.assertEqual(page.count(b'id="language-form"'), 1)
        self.assertEqual(page.count(b'id="color-scheme-form"'), 1)
        keys = {"p256dh": value["publicKey"], "auth": web_push.b64(b"0123456789abcdef")}
        endpoint = "https://fcm.googleapis.com/fcm/send/device"
        self.assertEqual(
            self.request(
                "/api/push/subscribe",
                {
                    "subscription": {"endpoint": "https://evil.test/x", "keys": keys},
                    "label": "Firefox on Linux",
                },
            )[0],
            400,
        )
        self.assertEqual(
            self.request(
                "/api/push/subscribe",
                {"subscription": {"endpoint": endpoint, "keys": keys}},
            )[0],
            400,
        )
        status, _, body = self.request(
            "/api/push/subscribe",
            {
                "subscription": {"endpoint": endpoint, "keys": keys},
                "label": "Firefox on Linux",
            },
        )
        device = json.loads(body)
        self.assertEqual(
            (status, device["device"], device["settings"]),
            (200, web_push.device(endpoint), web_push.DEFAULTS),
        )
        chosen = {**web_push.DEFAULTS, "waiting": False, "lead": 5}
        self.assertEqual(
            self.request(
                "/api/push/settings", {"device": device["device"], "settings": chosen}
            )[0],
            200,
        )
        listed = json.loads(self.request("/api/push")[2])["devices"]
        self.assertEqual(
            [(item["label"], item["settings"]) for item in listed],
            [("Firefox on Linux", chosen)],
        )
        self.assertNotIn(endpoint, json.dumps(listed))
        self.assertEqual(
            self.request(
                "/api/push/settings",
                {"device": device["device"], "settings": {**chosen, "lead": 2}},
            )[0],
            400,
        )
        self.assertEqual(
            self.request(
                "/api/push/settings", {"device": "0" * 16, "settings": chosen}
            )[0],
            400,
        )
        self.assertEqual(
            self.request("/api/push/settings", {"settings": chosen})[0], 400
        )
        # A linked phone without Web Push keeps its own choices too.
        pairing = app_link.pair(self.store, "Pixel 7")
        app_link.confirm(self.store, self.id, pairing["code"])
        phone = app_link.claim(self.store, pairing["secret"])
        self.assertEqual(
            self.request(
                "/api/push/settings",
                {"link": phone["id"], "settings": {**web_push.DEFAULTS, "chat": False}},
            )[0],
            200,
        )
        self.assertFalse(
            json.loads(self.request("/api/push")[2])["links"][0]["settings"]["chat"]
        )
        csrf, self.csrf = self.csrf, "x" * 43
        self.assertEqual(
            self.request("/api/push/unsubscribe", {"endpoint": endpoint})[0], 403
        )
        self.csrf = csrf
        # Account turns another device off by its name.
        self.assertEqual(
            self.request(
                "/api/push/unsubscribe",
                {"device": device["device"], "endpoint": endpoint},
            )[0],
            400,
        )
        self.assertEqual(
            json.loads(
                self.request("/api/push/unsubscribe", {"device": device["device"]})[2]
            )["devices"],
            [],
        )
        self.assertEqual(web_push.account(self.store, self.id)["subscriptions"], [])
        self.assertEqual(self.request("/sw.js")[1]["Cache-Control"], "public, no-cache")

    def test_finished_and_waiting_work_is_announced_in_the_account_language(self):
        sent = []
        self.gateway.notify = lambda user, kind, message, **options: sent.append(
            (user, kind, message)
        )
        self.store.website_language(self.id, "zh-CN")
        chat = {"user": self.id, "host": "gm.example.test", "chat": "a" * 32}
        job = {
            "user": self.id,
            "host": "gm.example.test",
            "kind": "gm",
            "date": "2026-10-21",
            "job": "b" * 32,
        }
        replies = {
            "messages": [
                {"role": "user", "text": "Hi"},
                {"role": "assistant", "text": "**Done** — your plan is " + "x" * 300},
            ]
        }
        with patch.object(
            self.gateway, "proxy", lambda *args: (200, {}, json.dumps(replies).encode())
        ):
            self.gateway.announce(chat, {"state": "idle"})
        self.gateway.announce(
            {**chat, "chat": "c" * 32},
            {
                "state": "waiting",
                "forms": [
                    {"title": "Questions", "fields": [{"title": "Which day works?"}]}
                ],
                "permissions": [],
            },
        )
        self.gateway.announce(job, {"state": "ready"})
        self.gateway.announce(
            job, {"state": "stopped", "label": "Something went wrong"}
        )
        (
            (user, kind, reply),
            (_, waiting_kind, waiting),
            (_, _, ready),
            (_, _, stopped),
        ) = sent
        self.assertEqual(
            (user, kind, reply["url"]), (self.id, "chat", "/chat?id=" + "a" * 32)
        )
        self.assertTrue(
            reply["body"].startswith("Done — your plan is")
            and len(reply["body"]) == 180
        )
        self.assertEqual(
            (waiting_kind, waiting["body"], waiting["url"]),
            ("waiting", "Which day works?", "/chat?id=" + "c" * 32),
        )
        self.assertEqual(ready["url"], "/d/2026-10-21/gm")
        self.assertNotEqual(
            ready["title"], "Your morning briefing is ready"
        )  # Chinese account.
        self.assertNotEqual(stopped["title"], ready["title"])

    def test_reconcile_announces_each_transition_once(self):
        announced = []
        self.gateway.announce = lambda ticket, result: announced.append(result["state"])
        ticket = {"user": self.id, "host": "gm.example.test", "chat": "a" * 32}
        for state in ("running", "waiting", "idle"):
            with self.store.db() as db:
                db.execute(
                    "INSERT OR REPLACE INTO metadata VALUES (?,?)",
                    ("generation", json.dumps(ticket, separators=(",", ":"))),
                )
            result = (
                {"state": state, "reservation_required": False}
                if state == "waiting"
                else {"state": state}
            )
            with patch.object(
                self.gateway,
                "proxy",
                lambda *args: (200, {}, json.dumps(result).encode()),  # noqa: B023
            ):
                self.gateway.reconcile_ticket()
                self.gateway.reconcile_ticket()
        self.assertEqual(announced, ["waiting", "idle"])

    def test_event_reminders_follow_each_devices_lead_time_once(self):
        from goodmorning.security import web_push

        sent = []
        self.gateway.notify = lambda user, kind, message, **options: sent.append(
            (kind, message["title"], options["only"])
        )
        reads = []

        def proxy(user, host, path, *args):
            reads.append(path)
            return (
                200,
                {},
                json.dumps(
                    {
                        "events": [
                            {
                                "key": "e1@x",
                                "subject": "Dentist",
                                "starts": start + 20 * 60,
                                "time": "15:00",
                                "location": "Town Clinic",
                            },
                            {
                                "key": "e2@x",
                                "subject": "Later",
                                "starts": start + 3600,
                                "time": "16:00",
                                "location": "",
                            },
                        ]
                    }
                ).encode(),
            )

        start = now = 1_800_000_000
        self.gateway.remind()
        self.assertEqual(reads, [])  # Nobody turned notifications on.
        keys = {
            "p256dh": web_push.public_key(self.store),
            "auth": web_push.b64(b"0123456789abcdef"),
        }
        laptop = web_push.subscribe(
            self.store,
            self.id,
            {"endpoint": "https://fcm.googleapis.com/x", "keys": keys},
            "Firefox on Linux",
        )["device"]
        early = web_push.subscribe(
            self.store,
            self.id,
            {"endpoint": "https://fcm.googleapis.com/y", "keys": keys},
            "Chrome on Android",
        )["device"]
        quiet = web_push.subscribe(
            self.store,
            self.id,
            {"endpoint": "https://fcm.googleapis.com/z", "keys": keys},
            "Edge on Windows",
        )["device"]
        web_push.settings(self.store, self.id, early, {**web_push.DEFAULTS, "lead": 30})
        web_push.settings(
            self.store, self.id, quiet, {**web_push.DEFAULTS, "events": False}
        )
        with (
            patch.object(self.gateway, "proxy", proxy),
            patch("goodmorning.security.briefing_gateway.time.time", lambda: now),
        ):
            self.gateway.remind()
            self.assertEqual(
                sent, [("events", "Dentist", early)]
            )  # 20 minutes away: only the 30-minute device.
            now += 6 * 60
            self.gateway.remind()
            self.gateway.remind()
        self.assertEqual(reads, ["/api/reminders", "/api/reminders"])
        self.assertEqual(
            sent, [("events", "Dentist", early), ("events", "Dentist", laptop)]
        )

    def reminder_backend(self, state, posted, statuses=None):
        def proxy(user, host, path, method, body, headers, *, internal=False):
            self.assertTrue(internal)
            if path == "/api/briefing-reminders":
                return 200, {}, json.dumps(state).encode()
            if method == "POST":
                posted.append((user, json.loads(body)))
                if statuses is not None:
                    statuses[json.loads(body)["id"]] = "running"
                return 202, {}, json.dumps({"lines": json.loads(body)["id"]}).encode()
            found = (statuses or {}).get(path.rsplit("/", 1)[1])
            return (
                (200, {}, json.dumps({"state": found}).encode())
                if found
                else (404, {}, b"{}")
            )

        return proxy

    def test_briefing_reminders_follow_each_devices_times_once_while_the_edition_is_missing(
        self,
    ):
        from datetime import datetime
        from zoneinfo import ZoneInfo

        from goodmorning.security import app_link, web_push

        sent = []
        self.gateway.notify = lambda user, kind, message, **target: sent.append(
            (kind, message["body"], message["url"], target)
        )
        keys = {
            "p256dh": web_push.public_key(self.store),
            "auth": web_push.b64(b"0123456789abcdef"),
        }
        laptop = web_push.subscribe(
            self.store,
            self.id,
            {"endpoint": "https://fcm.googleapis.com/x", "keys": keys},
            "Firefox on Linux",
        )["device"]
        late = web_push.subscribe(
            self.store,
            self.id,
            {"endpoint": "https://fcm.googleapis.com/y", "keys": keys},
            "Chrome on Android",
        )["device"]
        quiet = web_push.subscribe(
            self.store,
            self.id,
            {"endpoint": "https://fcm.googleapis.com/z", "keys": keys},
            "Edge on Windows",
        )["device"]
        web_push.settings(
            self.store,
            self.id,
            late,
            {**web_push.DEFAULTS, "gm_time": "08:00", "gn_time": "01:30"},
        )
        web_push.settings(
            self.store, self.id, quiet, {**web_push.DEFAULTS, "gm": False, "gn": False}
        )
        pairing = app_link.pair(self.store, "Pixel 7")
        app_link.confirm(self.store, self.id, pairing["code"])
        phone = app_link.claim(self.store, pairing["secret"])
        app_link.verify(
            self.store, phone["token"], True
        )  # This phone posts notifications itself.
        lines = {
            "gm": ["Morning one", "Morning two", "Morning three"],
            "gn": ["Evening one", "Evening two", "Evening three"],
        }
        state = {
            "date": "2026-10-26",
            "timezone": "Europe/London",
            "editions": {"gm": "missing", "gn": "missing"},
            "lines": lines,
            "write": False,
        }
        at = lambda day, clock: (
            datetime.fromisoformat(day + "T" + clock)
            .replace(tzinfo=ZoneInfo("Europe/London"))
            .timestamp()
        )
        posted = []
        with patch.object(self.gateway, "proxy", self.reminder_backend(state, posted)):
            self.gateway.remind_briefings(at("2026-10-26", "06:59"))
            self.assertEqual(sent, [])
            for _ in range(2):
                self.gateway.remind_briefings(at("2026-10-26", "07:03"))
            morning = (
                "Morning "
                + ("one", "two", "three")[datetime(2026, 10, 26).toordinal() % 3]
            )
            self.assertEqual(
                sent,
                [
                    ("gm", morning, "/d/2026-10-26/gm", {"only": laptop}),
                    ("gm", morning, "/d/2026-10-26/gm", {"phone": phone["id"]}),
                ],
            )
            sent.clear()
            state["editions"]["gm"] = "working"
            self.gateway.remind_briefings(
                at("2026-10-26", "08:01")
            )  # Being prepared: no reminder for the later device.
            state["editions"]["gm"] = "missing"
            self.gateway.remind_briefings(at("2026-10-26", "08:10"))
            self.assertEqual(sent, [])  # Checked once at its time; never sent later.
            with self.store.db() as db:
                db.execute(
                    "INSERT INTO metadata VALUES (?,?)",
                    (
                        "generation",
                        json.dumps(
                            {
                                "user": self.id,
                                "host": "gm.example.test",
                                "date": "2026-10-26",
                                "kind": "gn",
                            }
                        ),
                    ),
                )
            self.gateway.remind_briefings(
                at("2026-10-26", "21:00")
            )  # Queued for generation already.
            with self.store.db() as db:
                db.execute("DELETE FROM metadata WHERE key='generation'")
            self.assertEqual(sent, [])
            self.gateway.remind_briefings(
                at("2026-10-27", "01:40")
            )  # Before the 04:00 rollover: still the 26th's evening.
            self.assertEqual(
                [(kind, url, target) for kind, _, url, target in sent],
                [("gn", "/d/2026-10-26/gn", {"only": late})],
            )
            sent.clear()
            self.gateway.remind_briefings(
                at("2026-10-27", "08:30")
            )  # Missed by more than an hour: skipped.
            self.assertEqual(sent, [])
        self.assertEqual(posted, [])

    def test_secretary_writes_reminder_lines_through_the_shared_line(self):
        from goodmorning.security import web_push

        keys = {
            "p256dh": web_push.public_key(self.store),
            "auth": web_push.b64(b"0123456789abcdef"),
        }
        web_push.subscribe(
            self.store,
            self.id,
            {"endpoint": "https://fcm.googleapis.com/x", "keys": keys},
            "Firefox on Linux",
        )
        state = {
            "date": "2026-10-26",
            "timezone": "Europe/London",
            "editions": {"gm": "ready", "gn": "ready"},
            "lines": {},
            "write": True,
        }
        posted, statuses = [], {}
        other = {"user": self.other, "host": "gm.example.test", "chat": "c" * 32}
        with self.store.db() as db:
            db.execute(
                "INSERT INTO metadata VALUES (?,?)",
                ("generation", json.dumps(other, separators=(",", ":"))),
            )
        with patch.object(
            self.gateway, "proxy", self.reminder_backend(state, posted, statuses)
        ):
            self.gateway.remind_briefings(1_800_000_000)
            self.assertEqual(
                posted, []
            )  # Waits behind other model work, and the owner never sees it waiting.
            self.assertEqual(self.gateway.queue_status(self.id)["queue"], [])
            self.gateway.remind_briefings(1_800_000_000 + 600)
            self.assertEqual(
                self.gateway.queue_status(self.other)["depth"], 1
            )  # Asked once.
            with self.store.db() as db:
                db.execute("DELETE FROM metadata WHERE key='generation'")
            self.gateway.pump_queue()
            ((user, body),) = posted
            self.gateway.reconcile_ticket()
            self.assertEqual(
                self.gateway.ticket(),
                {"user": self.id, "host": "gm.example.test", "lines": body["id"]},
            )
            statuses[body["id"]] = "ready"
            self.gateway.reconcile_ticket()
            self.assertIsNone(self.gateway.ticket())
            # A request the backend never received cannot be running.
            with self.store.db() as db:
                db.execute(
                    "INSERT INTO metadata VALUES (?,?)",
                    (
                        "generation",
                        json.dumps(
                            {
                                "user": self.id,
                                "host": "gm.example.test",
                                "lines": "d" * 32,
                                "dispatching": True,
                            },
                            separators=(",", ":"),
                        ),
                    ),
                )
            self.gateway.reconcile_ticket()
            self.assertIsNone(self.gateway.ticket())
        self.assertEqual(user, self.id)

    def test_browsers_cannot_reach_the_gateways_own_reminder_routes(self):
        self.permanent()
        self.assertEqual(self.request("/api/briefing-reminders")[0], 403)
        self.assertEqual(
            self.request("/api/briefing-reminders/lines", {"id": "a" * 32})[0], 403
        )
        self.assertEqual(
            self.request("/api/briefing-reminders/lines/" + "a" * 32)[0], 403
        )
        self.assertFalse(
            any(path.startswith("/api/briefing-reminders") for path, _ in self.received)
        )

    def test_phone_pairing_sync_and_chat_through_the_gateway(self):
        from goodmorning.security import app_link

        def phone(path, body=None, headers=None, method=None):
            cookie, self.cookie = self.cookie, None
            try:
                return self.request(
                    path,
                    body,
                    headers={"Origin": "", "Sec-Fetch-Site": "", **(headers or {})},
                    method=method,
                )
            finally:
                self.cookie = cookie

        status, _, body = phone("/api/app/pair", {"label": "Pixel 7"})
        pairing = json.loads(body)
        self.assertEqual(status, 200)
        waiting = lambda: json.loads(
            phone(
                "/api/app/pair", headers={"X-GoodMorning-Pairing": pairing["secret"]}
            )[2]
        )
        self.assertEqual(waiting(), {"pending": True})
        self.assertEqual(
            phone("/api/app/pair", headers={"X-GoodMorning-Pairing": "wrong"})[0], 404
        )
        self.assertEqual(phone("/api/app/sync")[0], 403)
        self.assertEqual(self.request("/api/app/links")[0], 401)
        self.permanent()
        self.assertEqual(self.request("/api/app/link", {"code": "AAAA-BBBB"})[0], 400)
        status, _, body = self.request("/api/app/link", {"code": pairing["code"]})
        self.assertEqual((status, json.loads(body)["label"]), (200, "Pixel 7"))
        claimed = waiting()
        token, waiting_id = claimed["token"], claimed["id"]
        self.assertEqual(
            phone(
                "/api/app/pair", headers={"X-GoodMorning-Pairing": pairing["secret"]}
            )[0],
            404,
        )
        app_link.record(
            self.store,
            self.id,
            "chat",
            {
                "title": "Your secretary replied",
                "body": "Done",
                "url": "/chat",
                "tag": "c",
            },
        )
        answers = {
            "/api/app-schedule": {"today": "2026-10-21", "days": []},
            "/api/app-profile": {"name": "Aria", "avatar": "f2", "image": None},
            "/api/reminders?hours=24": {"events": []},
            "/api/app-chat": {
                "chat": {
                    "id": "a" * 32,
                    "mode": "secretary",
                    "title": "Plan",
                    "unread": True,
                    "active": 200,
                }
            },
            "/api/chats/" + "a" * 32: {
                "state": "idle",
                "messages": [
                    {"id": "m1", "role": "assistant", "text": "**All** set"},
                    {
                        "id": "undelivered:" + "b" * 32,
                        "role": "user",
                        "kind": "undelivered",
                        "text": "Also this",
                        "attachments": [
                            {"id": "f" * 32, "name": "a.txt", "size": 3, "mime": "x"}
                        ],
                        "turn": "b" * 32,
                    },
                ],
            },
            "/api/app-briefings": {
                "date": "2026-10-21",
                "editions": {"gm": {"state": "missing"}, "gn": {"state": "missing"}},
            },
            "/api/app-weather": {
                "city": "London",
                "frame": {"start": "2026-10-21T06:00"},
            },
        }
        with patch.object(
            self.gateway,
            "proxy",
            lambda user, host, path, *args, **kwargs: (
                200,
                {},
                json.dumps(answers[path]).encode(),
            ),
        ):
            status, headers, body = phone(
                "/api/app/sync?after=0", headers={"X-GoodMorning-App": token}
            )
        value = json.loads(body)
        self.assertEqual((status, headers["Cache-Control"]), (200, "no-store"))
        # The chat summary's route passes the real proxy allowlist for the phone's sync only.
        self.assertEqual(self.request("/api/app-chat")[0], 403)
        self.assertNotIn("/api/app-chat", [path for path, _ in self.received])
        phone("/api/app/sync?after=0", headers={"X-GoodMorning-App": token})
        self.assertIn("/api/app-chat", [path for path, _ in self.received])
        self.assertEqual(
            value["chat"],
            {
                "id": "a" * 32,
                "title": "Plan",
                "state": "idle",
                "unread": True,
                "active": 200,
                "reply": "All set",
                "reply_id": "m1",
                "undelivered": {
                    "id": "b" * 32,
                    "text": "Also this",
                    "attachments": [{"id": "f" * 32, "name": "a.txt", "size": 3}],
                },
            },
        )
        self.assertEqual([item["body"] for item in value["notifications"]], ["Done"])
        self.assertEqual(
            (value["schedule"]["today"], value["reminders"]), ("2026-10-21", [])
        )
        self.assertEqual(
            (value["device"], value["settings"]),
            (waiting_id, app_link.links(self.store, self.id)[0]["settings"]),
        )
        self.assertEqual(
            (value["secretary"]["name"], value["appearance"]["day"]),
            ("Aria", "morning-sky"),
        )
        self.assertEqual(value["language"], "en")
        # Widgets follow the language chosen on the website, not the phone's.
        self.store.website_language(self.id, "zh-CN")
        with patch.object(
            self.gateway,
            "proxy",
            lambda user, host, path, *args, **kwargs: (
                200,
                {},
                json.dumps(answers[path]).encode(),
            ),
        ):
            self.assertEqual(
                json.loads(
                    phone(
                        "/api/app/sync?after=0", headers={"X-GoodMorning-App": token}
                    )[2]
                )["language"],
                "zh-CN",
            )
        self.store.website_language(self.id, "en")
        # Widgets follow the colors chosen on this phone, which the app names when it opens the site.
        sync = lambda: json.loads(
            phone("/api/app/sync?after=0", headers={"X-GoodMorning-App": token})[2]
        )["appearance"]
        with patch.object(
            self.gateway,
            "proxy",
            lambda user, host, path, *args, **kwargs: (
                200,
                {},
                json.dumps(answers[path]).encode(),
            ),
        ):
            self.store.website_color_schemes(
                self.id, {"style": "soft", "day": "classic", "night": "classic"}
            )
            self.assertEqual(
                sync()["day"], "classic"
            )  # Not chosen on the phone yet: the account's earlier choice.
            self.assertNotIn(
                "GoodMorningLink",
                "\n".join(self.request("/app?link=" + "0" * 16 + "&b=1")[1].values()),
            )
            pixel = {"style": "pixel", "day": "warm", "night": "starry"}
            device = "GoodMorningAppearance=" + colors.cookie(pixel)
            headers = self.request(
                "/app?link=" + waiting_id + "&b=1",
                headers={"Cookie": self.cookie + "; " + device},
            )[1]
            self.assertIn("GoodMorningLink=" + waiting_id + ";", headers["Set-Cookie"])
            self.assertEqual(sync(), {**pixel, "widgets": "clock"})
            picnic = {"style": "soft", "day": "picnic", "night": "picnic"}
            self.assertEqual(
                self.request(
                    "/api/color-schemes",
                    picnic,
                    headers={"Cookie": self.cookie + "; GoodMorningLink=" + waiting_id},
                )[0],
                200,
            )
            self.assertEqual(sync(), {**picnic, "widgets": "clock"})
            self.assertEqual(
                self.store.website_color_schemes(self.id)["day"], "classic"
            )
        self.assertEqual(value["briefings"]["editions"]["gm"], {"state": "missing"})
        self.assertEqual(
            value["weather"], {"city": "London", "frame": {"start": "2026-10-21T06:00"}}
        )
        # A request still waiting in the shared queue already counts as being prepared.
        queue = {
            "queue": [
                {
                    "work": "generate",
                    "position": 1,
                    "date": "2026-10-21",
                    "edition": "gn",
                }
            ],
            "depth": 1,
            "active": True,
        }
        with (
            patch.object(
                self.gateway,
                "proxy",
                lambda user, host, path, *args, **kwargs: (
                    200,
                    {},
                    json.dumps(answers[path]).encode(),
                ),
            ),
            patch.object(self.gateway, "queue_status", lambda user: queue),
        ):
            editions = json.loads(
                phone("/api/app/sync?after=0", headers={"X-GoodMorning-App": token})[2]
            )["briefings"]["editions"]
        self.assertEqual(
            editions, {"gm": {"state": "missing"}, "gn": {"state": "working"}}
        )
        generated = []
        self.gateway.generate = lambda user, host, raw, headers: (
            generated.append((user, json.loads(raw)))
            or (202, {"Content-Type": "application/json"}, b'{"job":"j"}')
        )
        with patch.object(
            self.gateway,
            "proxy",
            lambda user, host, path, *args, **kwargs: (
                200,
                {},
                b'{"date":"2026-10-21","timezone":"Europe/London"}',
            ),
        ):
            self.assertEqual(
                phone(
                    "/api/app/generate",
                    {"kind": "gn"},
                    headers={"X-GoodMorning-App": token},
                )[0],
                202,
            )
            self.assertEqual(
                phone(
                    "/api/app/generate",
                    {"kind": "gx"},
                    headers={"X-GoodMorning-App": token},
                )[0],
                400,
            )
            self.assertEqual(
                phone(
                    "/api/app/generate",
                    {"kind": "gm"},
                    headers={"X-GoodMorning-App": "gma_wrong"},
                )[0],
                403,
            )
        self.assertEqual(generated, [(self.id, {"date": "2026-10-21", "kind": "gn"})])
        sent = []

        # Through the real chat path: the widget's source is the gateway's own word, not a client field.
        def proxy(user, host, path, method, raw, headers, **_):
            if method == "GET":
                return 200, {}, b'{"state":"running"}'
            sent.append((user, path, json.loads(raw)))
            return 202, {"Content-Type": "application/json"}, b'{"chat":"x"}'

        self.gateway.proxy = proxy
        self.assertEqual(
            phone(
                "/api/app/chat",
                {"text": "Plan my day"},
                headers={"X-GoodMorning-App": token},
            )[0],
            202,
        )
        self.assertEqual(
            phone(
                "/api/app/chat",
                {"text": "More", "chat": "b" * 32},
                headers={"X-GoodMorning-App": token},
            )[0],
            202,
        )
        self.assertEqual(
            phone(
                "/api/app/chat",
                {"text": "x"},
                headers={"X-GoodMorning-App": "gma_wrong"},
            )[0],
            403,
        )
        # The first starts at once; the second waits in line behind it with its source kept.
        ((user, path, new),) = sent
        self.assertEqual(
            (user, path, new["mode"], new["text"], new["source"]),
            (self.id, "/api/chats", "secretary", "Plan my day", "widget"),
        )
        self.assertRegex(new["id"], "^[a-f0-9]{32}$")
        # With the account's names as the pop-ups list them for this phone, and the gateway's own page
        # token, hashed.
        self.assertEqual(
            new["targets"], self.gateway.widget_targets(self.id, waiting_id)
        )
        self.assertRegex(new["page_hash"], "^[a-f0-9]{64}$")
        with self.store.db() as db:
            (waiting,) = self.gateway._read_queue(db)
        self.assertEqual(
            (waiting["path"], waiting["body"]["text"], waiting["body"]["source"]),
            ("/api/chats/" + "b" * 32 + "/messages", "More", "widget"),
        )
        # A browser cannot claim to be the widget.
        self.assertEqual(
            self.request(
                "/api/chats",
                {"id": "e" * 32, "mode": "secretary", "text": "x", "source": "widget"},
            )[0],
            400,
        )
        # Nor send the account's names as if the gateway had listed them.
        self.assertEqual(
            self.request(
                "/api/chats",
                {
                    "id": "e" * 32,
                    "mode": "secretary",
                    "text": "x",
                    "targets": {"devices": [], "phones": []},
                },
            )[0],
            400,
        )

        def enabled(value):
            with self.store.db() as db:
                db.execute("UPDATE users SET enabled=? WHERE id=?", (value, self.id))

        enabled(0)
        self.assertEqual(
            phone("/api/app/sync", headers={"X-GoodMorning-App": token})[0], 403
        )
        self.assertEqual(
            phone("/api/app/chat", {"text": "x"}, headers={"X-GoodMorning-App": token})[
                0
            ],
            403,
        )
        enabled(1)
        links = json.loads(self.request("/api/app/links")[2])["links"]
        self.assertEqual(
            self.request("/api/app/unlink", {"id": links[0]["id"]})[0], 200
        )
        self.assertEqual(
            phone("/api/app/sync", headers={"X-GoodMorning-App": token})[0], 403
        )

    def test_app_leaving_chrome_signs_in_keeps_its_colors_and_follows_running_work(
        self,
    ):
        from goodmorning.security import app_link, web_push

        def phone(path, body=None, headers=None):
            cookie, self.cookie = self.cookie, None
            try:
                return self.request(
                    path,
                    body,
                    headers={"Origin": "", "Sec-Fetch-Site": "", **(headers or {})},
                )
            finally:
                self.cookie = cookie

        self.permanent()
        pairing = app_link.pair(self.store, "Pixel 7")
        app_link.confirm(self.store, self.id, pairing["code"])
        linked = app_link.claim(self.store, pairing["secret"])
        token = {"X-GoodMorning-App": linked["token"]}
        # The app's WebView gets its own remembered sign-in through the phone's token.
        self.assertEqual(
            phone("/api/app/signin", {}, headers={"X-GoodMorning-App": "gma_wrong"})[0],
            403,
        )
        self.assertEqual(
            phone("/api/app/signin", {"user": self.other}, headers=token)[0], 400
        )
        status, _, body = phone("/api/app/signin", {}, headers=token)
        cookie = json.loads(body)["cookie"]
        self.assertEqual(status, 200)
        self.assertRegex(
            cookie,
            "^"
            + COOKIE
            + "=[A-Za-z0-9_-]{43}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age="
            + str(REMEMBER_SECONDS)
            + "$",
        )
        session = self.store.session(
            cookie.split(";")[0].split("=", 1)[1], "gm.example.test"
        )
        self.assertEqual((session["user_id"], session["remembered"]), (self.id, 1))
        # A new view on the phone takes the colors the phone chose before, rather than replacing them.
        pixel = {"style": "pixel", "day": "warm", "night": "starry"}
        app_link.appearance(self.store, self.id, linked["id"], pixel)
        headers = self.request(
            "/app?link=" + linked["id"] + "&b=1",
            headers={"Cookie": cookie.split(";")[0]},
        )[1]
        self.assertIn(
            "GoodMorningAppearance=" + colors.cookie(pixel) + ";", headers["Set-Cookie"]
        )
        self.assertEqual(app_link.links(self.store, self.id)[0]["appearance"], pixel)
        # The widget theme chosen in the app's Settings reaches the phone with its summary.
        self.assertEqual(
            self.request("/api/app/widgets", {"link": linked["id"], "theme": "sunset"})[
                0
            ],
            400,
        )
        self.assertEqual(
            json.loads(
                self.request(
                    "/api/app/widgets", {"link": linked["id"], "theme": "phone"}
                )[2]
            ),
            {"theme": "phone"},
        )
        with patch.object(self.gateway, "proxy", lambda *args: (404, {}, b"{}")):
            self.assertEqual(
                json.loads(phone("/api/app/sync?after=0", headers=token)[2])[
                    "appearance"
                ],
                {**pixel, "widgets": "phone"},
            )
        # A Chrome subscription made in the app names its phone, so the updated app can retire it.
        keys = {
            "p256dh": json.loads(self.request("/api/push")[2])["publicKey"],
            "auth": web_push.b64(b"0123456789abcdef"),
        }
        subscription = {
            "endpoint": "https://fcm.googleapis.com/fcm/send/phone",
            "keys": keys,
        }
        self.assertEqual(
            self.request(
                "/api/push/subscribe",
                {"subscription": subscription, "label": "GoodMorning app on Android"},
                headers={"Cookie": self.cookie + "; GoodMorningLink=" + linked["id"]},
            )[0],
            200,
        )
        self.assertTrue(
            json.loads(self.request("/api/push")[2])["devices"][0]["linked"]
        )
        # The summary says while the account's work runs or waits in the queue, so the app checks again soon.
        answers = lambda user, host, path, *args, **kwargs: (404, {}, b"{}")
        busy = lambda: json.loads(phone("/api/app/sync?after=0", headers=token)[2])[
            "busy"
        ]
        with patch.object(self.gateway, "proxy", answers):
            self.assertFalse(busy())
            with self.store.db() as db:
                db.execute(
                    "INSERT INTO metadata VALUES (?,?)",
                    ("generation", json.dumps({"user": self.other, "chat": "c" * 32})),
                )
            self.assertFalse(busy())
            with self.store.db() as db:
                self.gateway._write_queue(
                    db,
                    [
                        {
                            "user": self.id,
                            "kind": "chat",
                            "candidate": {"chat": "d" * 32},
                            "body": {},
                        }
                    ],
                )
            self.assertTrue(busy())
            with self.store.db() as db:
                self.gateway._write_queue(db, [])
                db.execute(
                    "UPDATE metadata SET value=? WHERE key=?",
                    (json.dumps({"user": self.id, "chat": "c" * 32}), "generation"),
                )
            self.assertTrue(busy())

    def test_phone_and_browser_ticks_reach_the_schedule_tick_route(self):
        def phone(path, body=None, headers=None):
            cookie, self.cookie = self.cookie, None
            try:
                return self.request(
                    path,
                    body,
                    headers={"Origin": "", "Sec-Fetch-Site": "", **(headers or {})},
                )
            finally:
                self.cookie = cookie

        pairing = json.loads(phone("/api/app/pair", {"label": "Pixel 7"})[2])
        self.permanent()
        self.request("/api/app/link", {"code": pairing["code"]})
        token = {
            "X-GoodMorning-App": json.loads(
                phone(
                    "/api/app/pair",
                    headers={"X-GoodMorning-Pairing": pairing["secret"]},
                )[2]
            )["token"]
        }
        calls = []

        def proxy(user, host, path, method, body, headers):
            calls.append((user, path, method, json.loads(body)))
            return 409, {"Content-Type": "application/json"}, b'{"error":"changed"}'

        tap = {
            "id": "task_0123456789abcdef",
            "date": "2026-10-13",
            "revision": 2,
            "done": True,
            "key": "phone-key-00000001",
        }
        with patch.object(self.gateway, "proxy", proxy):
            self.assertEqual(
                phone(
                    "/api/app/schedule/tick",
                    tap,
                    headers={"X-GoodMorning-App": "gma_wrong"},
                )[0],
                403,
            )
            self.assertEqual(calls, [])
            self.assertEqual(
                phone("/api/app/schedule/tick", tap, headers=token)[0], 409
            )
            self.assertEqual(calls, [(self.id, "/api/schedule/tick", "POST", tap)])
            self.assertEqual(self.request("/api/schedule/tick", tap)[0], 409)
            self.assertEqual(calls[-1], (self.id, "/api/schedule/tick", "POST", tap))

    def test_phone_quick_notes_are_saved_and_sorted_through_a_secretary_chat(self):
        def phone(path, body=None, headers=None):
            cookie, self.cookie = self.cookie, None
            try:
                return self.request(
                    path,
                    body,
                    headers={"Origin": "", "Sec-Fetch-Site": "", **(headers or {})},
                )
            finally:
                self.cookie = cookie

        pairing = json.loads(phone("/api/app/pair", {"label": "Pixel 7"})[2])
        self.permanent()
        self.request("/api/app/link", {"code": pairing["code"]})
        token = {
            "X-GoodMorning-App": json.loads(
                phone(
                    "/api/app/pair",
                    headers={"X-GoodMorning-Pairing": pairing["secret"]},
                )[2]
            )["token"]
        }
        calls = []
        batch = {
            "text": "Quick notes to sort\n\n1. Oat milk",
            "notes": [{"id": "a" * 32, "text": "Oat milk"}],
            "remaining": 0,
        }

        def proxy(user, host, path, method, body, headers):
            calls.append((path, method, body and json.loads(body)))
            answer = {
                "/api/notes": {"id": "a" * 32, "deleted": False}
                if method == "POST"
                else {"notes": [], "total": 0, "pending": 1},
                "/api/notes/batch": batch,
                "/api/notes/sorted": {"chat": "x"},
            }[path]
            return 200, {}, json.dumps(answer).encode()

        started = []
        self.gateway.chat_message = lambda user, host, path, raw, headers: (
            started.append((path, json.loads(raw))) or (202, {}, b"{}")
        )
        with patch.object(self.gateway, "proxy", proxy):
            note = {"id": "a" * 32, "text": "Oat milk", "created": 1_789_714_800_000}
            self.assertEqual(phone("/api/app/note", note, headers=token)[0], 200)
            self.assertEqual(
                phone(
                    "/api/app/note", note, headers={"X-GoodMorning-App": "gma_wrong"}
                )[0],
                403,
            )
            self.assertEqual(
                json.loads(phone("/api/app/notes", headers=token)[2])["pending"], 1
            )
            self.assertEqual(
                phone("/api/app/notes/sort", {"x": 1}, headers=token)[0], 400
            )
            self.assertEqual(started, [])
            status, _, body = phone("/api/app/notes/sort", {}, headers=token)
            chat = json.loads(body)["chat"]
            self.assertEqual(status, 202)
            self.assertEqual(
                started,
                [
                    (
                        "/api/chats",
                        {"id": chat, "mode": "secretary", "text": batch["text"]},
                    )
                ],
            )
            self.assertIn(
                ("/api/notes/sorted", "POST", {"chat": chat, "notes": batch["notes"]}),
                calls,
            )
            batch = {"text": None, "notes": [], "remaining": 0}
            self.assertEqual(phone("/api/app/notes/sort", {}, headers=token)[0], 409)
            self.assertEqual(len(started), 1)
            # A refused chat leaves the notes unsorted.
            batch = {
                "text": "Quick notes to sort\n\n1. Bread",
                "notes": [{"id": "b" * 32, "text": "Bread"}],
                "remaining": 0,
            }
            self.gateway.chat_message = lambda *args: (
                429,
                {"Content-Type": "application/json"},
                b'{"error":"busy"}',
            )
            calls.clear()
            self.assertEqual(phone("/api/app/notes/sort", {}, headers=token)[0], 429)
            self.assertNotIn("/api/notes/sorted", [path for path, *_ in calls])

    def test_login_cookie_and_initial_password_gate(self):
        session = self.login()
        self.assertTrue(session["temporary"])
        self.assertEqual(self.request("/")[1]["Location"], "/password")
        self.csrf = session["csrf"]
        self.assertEqual(self.request("/api/generate", {})[0], 403)
        _, headers, _ = self.request("/login", headers={"Cookie": ""})
        cookie = headers["Set-Cookie"]
        for value in ("Secure", "HttpOnly", "SameSite=Strict", "Path=/"):
            self.assertIn(value, cookie)
        self.assertNotIn("Domain=", cookie)
        self.assertEqual(self.received, [])

    def test_failed_logins_are_indistinguishable_unpromoted_and_rate_limited(self):
        _, headers, content = self.request("/login")
        self.cookie = headers["Set-Cookie"].split(";")[0]
        self.csrf = re.search(b'data-csrf="([a-f0-9]+)"', content)[1].decode()
        wrong = self.request(
            "/api/auth/login", {"username": "alice", "password": "wrong-alice-secret1"}
        )
        unknown = self.request(
            "/api/auth/login",
            {"username": "mallory", "password": "temporary-alice-secret1"},
        )
        self.assertEqual((wrong[0], wrong[2]), (unknown[0], unknown[2]))
        self.assertEqual(wrong[0], 403)
        self.assertNotIn("Set-Cookie", wrong[1])
        self.assertEqual(self.request("/")[1]["Location"], "/login")
        self.assertIsNone(
            self.store.session(self.cookie.split("=", 1)[1], "gm.example.test")[
                "user_id"
            ]
        )
        statuses = [
            self.request(
                "/api/auth/login",
                {"username": "alice", "password": "wrong-alice-secret1"},
            )[0]
            for _ in range(5)
        ]
        self.assertEqual(statuses[-1], 429)
        self.assertEqual(
            self.request(
                "/api/auth/login",
                {"username": "alice", "password": "temporary-alice-secret1"},
            )[0],
            429,
        )
        self.assertEqual(self.received, [])

    def test_requests_not_forwarded_over_https_are_refused(self):
        for proto in ("http", ""):
            self.assertEqual(
                self.request("/login", headers={"X-Forwarded-Proto": proto})[0], 403
            )
            self.assertEqual(
                self.request(
                    "/api/auth/login",
                    {"username": "alice", "password": "temporary-alice-secret1"},
                    headers={"X-Forwarded-Proto": proto},
                )[0],
                403,
            )
        self.assertEqual(self.received, [])

    def test_remembered_login_cookie_survives_password_replacement(self):
        session = self.login(remember=True)
        self.csrf = session["csrf"]
        status, headers, _ = self.request(
            "/api/auth/password",
            {
                "current": "temporary-alice-secret1",
                "replacement": "permanent-alice-secret1",
            },
        )
        self.assertEqual(status, 200)
        cookie = headers["Set-Cookie"]
        for value in (
            "Secure",
            "HttpOnly",
            "SameSite=Strict",
            "Max-Age=" + str(REMEMBER_SECONDS),
        ):
            self.assertIn(value, cookie)
        self.assertNotIn("Domain=", cookie)
        self.assertEqual(
            self.store.session(
                cookie.split(";")[0].split("=", 1)[1], "gm.example.test"
            )["remembered"],
            1,
        )

    def test_password_controls_and_cache_versioned_assets(self):
        _, _, page = self.request("/login")
        self.assertIn(b'data-password-target="password-password"', page)
        self.assertIn(b'aria-pressed="false"', page)
        self.assertIn(b'name="remember"', page)
        self.assertNotRegex(page, rb'name="remember"[^>]*checked')
        versions = re.findall(rb"/assets/([a-f0-9]{64})/auth\.(?:css|js)", page)
        self.assertEqual(len(versions), 2)
        for path in re.findall(rb'(?:href|src)="([^"]+/auth\.(?:css|js))"', page):
            status, headers, _ = self.request(path.decode())
            self.assertEqual(status, 200)
            self.assertIn("immutable", headers["Cache-Control"])
        self.login()
        _, _, page = self.request("/password")
        for name in ("current", "replacement", "repeat"):
            self.assertIn(
                ('data-password-target="password-' + name + '"').encode(), page
            )

    def test_non_boolean_remember_is_rejected(self):
        _, headers, content = self.request("/login")
        self.cookie = headers["Set-Cookie"].split(";")[0]
        self.csrf = re.search(b'data-csrf="([a-f0-9]+)"', content)[1].decode()
        self.assertEqual(
            self.request(
                "/api/auth/login",
                {
                    "username": "alice",
                    "password": "temporary-alice-secret1",
                    "remember": "false",
                },
            )[0],
            400,
        )
        self.assertEqual(self.received, [])

    def test_account_scoped_backend_and_csrf_translation(self):
        self.permanent()
        status, headers, content = self.request("/")
        self.assertEqual(status, 200)
        self.assertIn(self.csrf.encode(), content)
        self.assertNotIn(("a" * 43).encode(), content)
        self.assertEqual(headers["Cache-Control"], "no-store")
        self.assertEqual(self.received[-1][0], "/gm")
        upstream = self.received[-1][1]
        self.assertEqual(upstream["Authorization"], "Bearer " + self.key)
        self.assertNotIn("Cookie", upstream)
        self.assertEqual(
            self.request("/api/generate", {"date": "2026-10-11", "kind": "gm"})[0], 202
        )

    def test_secretary_host_maps_root_to_chat_with_separate_host_cookie(self):
        self.gateway.hosts["sec.example.test"] = "sec"
        self.permanent()
        headers = {"Host": "sec.example.test"}
        self.assertEqual(self.request("/", headers=headers)[0], 302)
        token, csrf = self.store.anonymous("sec.example.test")  # noqa: RUF059
        pre = self.store.session(token, "sec.example.test")
        token, _, _ = self.store.login(
            "alice", "permanent-alice-secret1", "sec.example.test", "192.0.2.3", pre
        )
        self.cookie = COOKIE + "=" + token
        status, _, page = self.request("/", headers=headers)
        self.assertEqual(status, 200)
        self.assertIn(b"Alice private record", page)
        self.assertEqual(self.received[-1][0], "/chat")
        self.assertEqual(
            {key.lower(): value for key, value in self.received[-1][1].items()}[
                "x-goodmorning-origin"
            ],
            "https://sec.example.test",
        )
        self.assertEqual(self.request("/")[0], 302)

    def test_cross_origin_missing_csrf_and_sibling_cookie_are_rejected(self):
        self.permanent()
        count = len(self.received)
        for headers in (
            {"Origin": "https://evil.test"},
            {"X-Briefing-CSRF": "wrong"},
            {"Sec-Fetch-Site": "cross-site"},
            {"Host": "gn.example.test"},
        ):
            self.assertEqual(self.request("/api/generate", {}, headers=headers)[0], 403)
        self.assertEqual(count, len(self.received))

    def test_no_web_registration_username_change_or_arbitrary_agent_api(self):
        self.permanent()
        for path in (
            "/api/auth/create",
            "/api/auth/rename",
            "/api/control",
            "/api/session/other/form/foreign/reply",
        ):
            self.assertEqual(self.request(path, {})[0], 403)
        for path in ("/../accounts.sqlite", "/api/session", "/auth/session"):
            self.assertEqual(self.request(path)[0], 403)

    def test_second_account_cannot_select_alice_backend(self):
        token, _ = self.store.anonymous("gm.example.test")
        pre = self.store.session(token, "gm.example.test")
        token, _, _ = self.store.login(
            "bob", "temporary-bob-secret1", "gm.example.test", "192.0.2.2", pre
        )
        session = self.store.session(token, "gm.example.test")
        token, _ = self.store.change_password(
            session, "temporary-bob-secret1", "permanent-bob-secret1", "192.0.2.2"
        )
        self.cookie = COOKIE + "=" + token
        self.assertEqual(self.request("/?user=" + self.id)[0], 503)
        self.assertEqual(self.received, [])

    def test_logout_revokes_cookie(self):
        self.permanent()
        self.assertEqual(self.request("/api/auth/logout", {})[0], 200)
        self.assertEqual(self.request("/")[0], 302)

    def test_generation_reservation_is_global_and_unknown_work_is_not_replayed(self):
        self.permanent()
        self.gateway.proxy = lambda *args: (
            202,
            {"Content-Type": "application/json"},
            b'{"job":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}',
        )
        self.assertEqual(
            self.request("/api/generate", {"date": "2026-10-11", "kind": "gm"})[0], 202
        )
        ticket = self.gateway.ticket()
        self.assertEqual(ticket["user"], self.id)
        self.assertEqual(ticket["job"], "a" * 32)
        status, _, data = self.gateway.generate(
            self.other, "gm.example.test", b'{"date":"2026-10-11","kind":"gn"}', {}
        )
        self.assertEqual(status, 202)
        queued = json.loads(data)
        self.assertTrue(queued.get("queued"))
        self.assertEqual(queued.get("position"), 1)
        self.assertEqual(self.gateway.ticket(), ticket)
        reopened = Gateway(self.store, self.gateway.hosts, testing=True)
        self.assertEqual(reopened.ticket(), ticket)
        self.assertEqual(reopened.queue_status(self.other)["depth"], 1)
        self.gateway.clear_ticket(ticket)
        self.assertIsNone(self.gateway.ticket())

    def test_invalid_generation_never_reserves_slot(self):
        self.permanent()
        self.assertEqual(self.request("/api/generate", {"kind": "gm"})[0], 400)
        self.assertIsNone(self.gateway.ticket())

    def test_chat_routes_require_login_and_remain_account_scoped(self):
        self.assertEqual(self.request("/chat")[0], 302)
        self.assertEqual(self.request("/api/chats")[0], 401)
        self.permanent()
        status, _, content = self.request("/chat")
        self.assertEqual(status, 200)
        self.assertIn(self.csrf.encode(), content)
        self.assertEqual(self.received[-1][0], "/chat")
        self.assertEqual(self.request("/api/chats/" + ("b" * 32))[0], 200)

    def test_chat_and_briefing_share_global_reservation(self):
        self.permanent()
        calls = []

        def proxy(*args):
            calls.append(args)
            if args[3] == "GET":
                return 200, {}, b'{"state":"waiting"}'
            return 202, {}, b'{"chat":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}'

        self.gateway.proxy = proxy
        body = {"id": "a" * 32, "mode": "secretary", "text": "Hello"}
        self.assertEqual(self.request("/api/chats", body)[0], 202)
        self.assertEqual(self.gateway.ticket()["chat"], "a" * 32)
        status, _, data = self.request(
            "/api/generate", {"date": "2026-10-11", "kind": "gm"}
        )
        self.assertEqual(status, 202)
        self.assertTrue(json.loads(data).get("queued"))
        other = {**body, "id": "b" * 32, "page": "c" * 32}
        status, _, data = self.gateway.chat_message(
            self.other, "gm.example.test", "/api/chats", json.dumps(other).encode(), {}
        )
        self.assertEqual(status, 202)
        self.assertTrue(json.loads(data).get("queued"))
        # A waiting message keeps only the page token's hash, never the token itself.
        with self.store.db() as db:
            stored = repr(
                [tuple(row) for row in db.execute("SELECT key, value FROM metadata")]
            )
            (waiting,) = [
                entry
                for entry in self.gateway._read_queue(db)
                if entry["kind"] == "chat"
            ]
        self.assertNotIn("c" * 32, stored)
        self.assertEqual(
            waiting["body"]["page_hash"], hashlib.sha256(b"c" * 32).hexdigest()
        )
        self.assertEqual(sum(args[3] == "POST" for args in calls), 1)
        self.assertEqual(self.gateway.queue_status(self.other)["depth"], 2)

    def test_global_queue_is_bounded_fifo_and_deduplicated(self):
        from goodmorning.security.briefing_gateway import MAX_QUEUE

        self.permanent()
        calls = []

        def proxy(*args):
            calls.append(args)
            if args[3] == "GET":
                return 200, {}, b'{"state":"running"}'
            return 202, {}, b'{"chat":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}'

        self.gateway.proxy = proxy
        first = {"id": "a" * 32, "mode": "secretary", "text": "First"}
        self.assertEqual(self.request("/api/chats", first)[0], 202)
        second = {"id": "b" * 32, "mode": "secretary", "text": "Second"}
        status, _, data = self.gateway.chat_message(
            self.other, "gm.example.test", "/api/chats", json.dumps(second).encode(), {}
        )
        self.assertEqual(status, 202)
        self.assertEqual(json.loads(data)["position"], 1)
        status, _, repeat = self.gateway.chat_message(
            self.other, "gm.example.test", "/api/chats", json.dumps(second).encode(), {}
        )
        self.assertEqual(status, 202)
        self.assertEqual(json.loads(repeat)["position"], 1)
        self.assertEqual(self.gateway.queue_status(self.other)["depth"], 1)
        for index in range(MAX_QUEUE - 1):
            body = {
                "id": format(index, "032x"),
                "mode": "secretary",
                "text": "Filler %d" % index,  # noqa: UP031
            }
            status, _, _ = self.gateway.chat_message(
                self.other,
                "gm.example.test",
                "/api/chats",
                json.dumps(body).encode(),
                {},
            )
            self.assertEqual(status, 202)
        status, _, data = self.gateway.chat_message(
            self.other,
            "gm.example.test",
            "/api/chats",
            json.dumps(
                {"id": "f" * 32, "mode": "secretary", "text": "Overflow"}
            ).encode(),
            {},
        )
        self.assertEqual(status, 429)
        self.assertIn("queue", json.loads(data)["error"].lower())
        self.assertEqual(sum(args[3] == "POST" for args in calls), 1)

    def test_pump_dispatches_queued_work_in_order_after_idle(self):
        self.permanent()
        states = {"active": True}
        dispatched = []

        def proxy(user, host, path, method, raw, headers):
            if method == "GET":
                return (
                    (200, {}, b'{"state":"idle"}')
                    if not states["active"]
                    else (200, {}, b'{"state":"running"}')
                )
            dispatched.append(json.loads(raw)["id"])
            states["active"] = True
            return 202, {}, b'{"chat":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}'

        self.gateway.proxy = proxy
        self.assertEqual(
            self.gateway.chat_message(
                self.id,
                "gm.example.test",
                "/api/chats",
                json.dumps(
                    {"id": "a" * 32, "mode": "secretary", "text": "First"}
                ).encode(),
                {},
            )[0],
            202,
        )
        self.assertEqual(
            self.gateway.chat_message(
                self.other,
                "gm.example.test",
                "/api/chats",
                json.dumps(
                    {"id": "b" * 32, "mode": "secretary", "text": "Second"}
                ).encode(),
                {},
            )[0],
            202,
        )
        self.assertEqual(dispatched, ["a" * 32])
        states["active"] = False
        status = self.gateway.queue_status(self.other)
        self.assertEqual(status["queue"], [])
        self.assertEqual(dispatched, ["a" * 32, "b" * 32])
        self.assertEqual(self.gateway.ticket()["chat"], "b" * 32)

    def queue_behind_alice(self, proxy):
        """Alice holds the slot; Bob's first message waits behind her."""
        self.permanent()
        self.gateway.proxy = proxy
        first = {"id": "a" * 32, "mode": "secretary", "text": "First"}
        second = {"id": "b" * 32, "mode": "secretary", "text": "Bob's words"}
        self.gateway.chat_message(
            self.id, "gm.example.test", "/api/chats", json.dumps(first).encode(), {}
        )
        _, _, data = self.gateway.chat_message(
            self.other, "gm.example.test", "/api/chats", json.dumps(second).encode(), {}
        )
        self.assertTrue(json.loads(data)["queued"], data)

    def test_a_queued_message_its_backend_refuses_is_reported_to_that_account(self):
        states = {"active": True, "answer": None}
        reports = []

        def proxy(user, host, path, method, raw, headers, **kwargs):
            if method == "GET":
                state = "running" if states["active"] else "idle"
                return 200, {}, json.dumps({"state": state}).encode()
            if path.endswith("/dropped"):
                reports.append((user, path, json.loads(raw)))
                if states["answer"] is None:
                    raise OSError("backend restarting")
                return states["answer"]
            if user == self.other:
                return 400, {}, b'{"error":"Answer the pending question first"}'
            return 202, {}, b'{"chat":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}'

        self.queue_behind_alice(proxy)
        states["active"] = False
        self.gateway.pump_queue()
        self.assertEqual(self.gateway.queue_status(self.other)["queue"], [])
        self.assertEqual(reports, [])  # Requests never deliver notices themselves.
        later = time.time()
        # Unreachable, refused for capacity, or an answer that doesn't confirm it: kept, and
        # each failure waits longer before that backend is tried again.
        for answer in (
            None,
            (400, {}, b'{"error":"Conversation storage needs administrator archival"}'),
            (200, {}, b"{}"),
        ):
            states["answer"] = answer
            tries = len(reports)
            self.gateway.report_dropped(now=later)
            self.assertEqual(len(reports), tries + 1)
            self.gateway.report_dropped(now=later + 1)
            self.assertEqual(len(reports), tries + 1)  # Backing off.
            later += 3600
        states["answer"] = (200, {}, json.dumps({"chat": "b" * 32}).encode())
        self.gateway.report_dropped(now=later)
        self.gateway.report_dropped(now=later + 3600)
        # Only Bob's own backend hears of Bob's message, until it confirms it.
        self.assertEqual({user for user, _, _ in reports}, {self.other})
        self.assertEqual(len(reports), 4)
        self.assertEqual(
            reports[-1][1:],
            (
                "/api/chats/" + "b" * 32 + "/dropped",
                {
                    "id": "b" * 32,
                    "text": "Bob's words",
                    "mode": "secretary",
                    "reason": "refused",
                    "created": reports[0][2]["created"],
                },
            ),
        )

    def test_a_crash_mid_dispatch_still_reports_the_message_once(self):
        states = {"active": True}
        reports = []

        def proxy(user, host, path, method, raw, headers, **kwargs):
            if method == "GET":
                state = "running" if states["active"] else "idle"
                return 200, {}, json.dumps({"state": state}).encode()
            if path.endswith("/dropped"):
                reports.append((user, json.loads(raw)["id"]))
                return 200, {}, json.dumps({"chat": path.split("/")[3]}).encode()
            if user == self.other:
                return 400, {}, b'{"error":"Refused"}'
            return 202, {}, b'{"chat":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}'

        self.queue_behind_alice(proxy)
        states["active"] = False

        def crash(entry):
            proxy(entry["user"], entry["host"], entry["path"], "POST", b"{}", {})
            raise SystemError("process killed after the backend answered")

        with patch.object(self.gateway, "_dispatch_queued", crash):
            self.gateway.pump_queue()
        self.assertEqual(self.gateway.queue_status(self.other)["queue"], [])
        # A new process over the same records: while the uncertain ticket still holds the
        # active generation slot, _recover_dispatching() must not prematurely mark it refused.
        restarted = Gateway(self.store, self.gateway.hosts, testing=True)
        restarted.proxy = proxy
        restarted.report_dropped()
        self.assertEqual(reports, [])
        # Once the uncertain slot expires or is cleared, the interrupted dispatch is reported once.
        with self.store.db() as db:
            db.execute(
                "INSERT OR REPLACE INTO metadata VALUES (?,?)",
                ("generation_since", json.dumps(time.time() - 3600)),
            )
        restarted.expire_ticket()
        restarted.report_dropped()
        restarted.report_dropped(now=time.time() + 3600)
        self.assertEqual(reports, [(self.other, "b" * 32)])

    def test_a_stalled_backend_never_delays_another_accounts_requests(self):
        stalled = threading.Event()
        self.addCleanup(stalled.set)

        def proxy(user, host, path, method, raw, headers, **kwargs):
            if path.endswith("/dropped"):
                stalled.wait(30)
                return 200, {}, b"{}"
            if method == "GET":
                return 200, {}, b'{"state":"idle"}'
            return 202, {}, json.dumps({"chat": "c" * 32}).encode()

        self.permanent()
        self.gateway.proxy = proxy
        with self.store.db() as db:
            self.gateway._record_dropped(
                db, [self.dropped_entry(self.id, "d" * 32)], "expired"
            )
        worker = threading.Thread(target=self.gateway.report_dropped, daemon=True)
        worker.start()
        started = time.monotonic()
        status, _, _ = self.gateway.chat_message(
            self.other,
            "gm.example.test",
            "/api/chats",
            json.dumps({"id": "c" * 32, "mode": "secretary", "text": "Hi"}).encode(),
            {},
        )
        self.gateway.queue_status(self.other)
        self.assertEqual(status, 202)
        self.assertLess(time.monotonic() - started, 2)
        self.assertTrue(worker.is_alive())  # Still waiting on Alice's backend, alone.

    def dropped_entry(self, user, message, enqueued=None):
        return {
            "kind": "chat",
            "candidate": {"user": user, "host": "gm.example.test", "chat": message},
            "user": user,
            "host": "gm.example.test",
            "path": "/api/chats",
            "body": {
                "id": message,
                "mode": "secretary",
                "text": "Synthetic private words",
            },
            "language": "en",
            "enqueued": enqueued or time.time(),
        }

    def test_a_notice_its_backend_keeps_refusing_never_holds_up_the_accounts_others(
        self,
    ):
        from goodmorning.security.briefing_gateway import DROPPED_KEY

        reports = []

        def proxy(user, host, path, method, raw, headers, **kwargs):
            message = json.loads(raw)["id"]
            reports.append(message)
            if message == "d" * 32:
                return 400, {}, b'{"error":"Invalid dropped message"}'
            time.sleep(0.2)
            return 200, {}, json.dumps({"chat": path.split("/")[3]}).encode()

        self.gateway.proxy = proxy
        with self.store.db() as db:
            for message in ("d" * 32, "e" * 32):
                self.gateway._record_dropped(
                    db, [self.dropped_entry(self.id, message)], "refused"
                )
        later = time.time()
        for _ in range(3):
            self.gateway.report_dropped(now=later)
            later += 3600
        self.assertIn("e" * 32, reports)
        with self.store.db() as db:
            self.assertEqual(
                [
                    entry["body"]["id"]
                    for entry in self.gateway._read_list(db, DROPPED_KEY)
                ],
                ["d" * 32],
            )

    def test_a_failed_notice_waits_from_its_failure_not_the_start_of_the_pass(self):
        from goodmorning.security.briefing_gateway import DROPPED_BACKOFF_SECONDS

        def proxy(user, host, path, method, raw, headers, **kwargs):
            time.sleep(0.3)  # Most of a call timeout, then no answer.
            raise TimeoutError

        self.gateway.proxy = proxy
        with self.store.db() as db:
            for user in (self.id, self.other):
                self.gateway._record_dropped(
                    db, [self.dropped_entry(user, "d" * 32)], "refused"
                )
        now = time.time()
        self.gateway.report_dropped(now=now)
        # The second account's call failed after the first's had taken its time too.
        self.assertGreaterEqual(
            self.gateway.dropped_backoff[self.other][0],
            now + 0.6 + DROPPED_BACKOFF_SECONDS[0],
        )

    def test_the_same_message_id_in_two_conversations_keeps_both_notices(self):
        from goodmorning.security.briefing_gateway import DISPATCHING_KEY, DROPPED_KEY

        first = self.dropped_entry(self.id, "d" * 32)
        second = first | {"candidate": first["candidate"] | {"chat": "e" * 32}}
        with self.store.db() as db:
            self.gateway._record_dropped(db, [first, second], "expired")
            self.assertEqual(
                [entry["chat"] for entry in self.gateway._read_list(db, DROPPED_KEY)],
                ["d" * 32, "e" * 32],
            )
            # Ending one conversation's dispatch leaves the other's record alone.
            self.gateway._write_list(db, DISPATCHING_KEY, [first, second])
            self.gateway._settle_dispatching(db, first, False)
            self.assertEqual(self.gateway._read_list(db, DISPATCHING_KEY), [second])
        # This process dispatching one conversation's message doesn't hide the other's as crashed.
        self.gateway.dispatching.add(self.gateway._message_key(first))
        self.gateway.proxy = lambda *args, **kwargs: (503, {}, b"{}")
        self.gateway._recover_dispatching()
        with self.store.db() as db:
            self.assertEqual(self.gateway._read_list(db, DISPATCHING_KEY), [])

    def test_crash_recovery_and_reconciliation_run_together_without_stalling(self):
        self.permanent()
        self.gateway.proxy = lambda *args, **kwargs: (
            200,
            {},
            b'{"state":"running"}',
        )
        with self.store.db() as db:
            self.gateway._write_list(
                db,
                "generation_dispatching",
                [self.dropped_entry(self.other, "d" * 32)],
            )
        done = []

        def recover():
            self.gateway._recover_dispatching()
            done.append("recovered")

        # Reconciliation holds generation_lock while it writes; recovery must not wait on it
        # while holding SQLite's write lock.
        with self.gateway.generation_lock:
            worker = threading.Thread(target=recover, daemon=True)
            worker.start()
            worker.join(3)
            self.assertEqual(done, ["recovered"])
        workers = [
            threading.Thread(target=task, daemon=True)
            for _ in range(5)
            for task in (
                self.gateway._recover_dispatching,
                self.gateway.reconcile_ticket,
            )
        ]
        for worker in workers:
            worker.start()
        for worker in workers:
            worker.join(10)
        self.assertFalse(any(worker.is_alive() for worker in workers))

    def test_notices_are_capped_per_account_and_given_up_after_days(self):
        from goodmorning.security.briefing_gateway import (
            DROPPED_KEEP_SECONDS,
            DROPPED_KEY,
            DROPPED_PER_ACCOUNT,
        )

        with self.store.db() as db:
            self.gateway._record_dropped(
                db, [self.dropped_entry(self.other, "e" * 32)], "refused"
            )
            with self.assertLogs(
                "goodmorning.security.briefing_gateway", "WARNING"
            ) as logs:
                for index in range(DROPPED_PER_ACCOUNT + 3):
                    self.gateway._record_dropped(
                        db,
                        [self.dropped_entry(self.id, format(index, "032x"))],
                        "refused",
                    )
            kept = self.gateway._read_list(db, DROPPED_KEY)
        self.assertEqual(
            [entry["user"] for entry in kept].count(self.id), DROPPED_PER_ACCOUNT
        )
        self.assertIn(self.other, [entry["user"] for entry in kept])
        self.assertEqual(len(logs.output), 3)
        self.assertNotIn("Synthetic private words", " ".join(logs.output))
        self.gateway.proxy = lambda *args, **kwargs: (503, {}, b"{}")
        with self.assertLogs(
            "goodmorning.security.briefing_gateway", "WARNING"
        ) as logs:
            self.gateway.report_dropped(now=time.time() + DROPPED_KEEP_SECONDS + 60)
        with self.store.db() as db:
            self.assertEqual(self.gateway._read_list(db, DROPPED_KEY), [])
        self.assertEqual(len(logs.output), DROPPED_PER_ACCOUNT + 1)
        self.assertIn("never confirmed", logs.output[0])

    def test_idle_ticket_is_released_without_new_traffic(self):
        self.permanent()
        states = {"active": True}

        def proxy(user, host, path, method, raw, headers):
            if method == "GET":
                return (
                    (200, {}, b'{"state":"idle"}')
                    if not states["active"]
                    else (200, {}, b'{"state":"running"}')
                )
            return 202, {}, b'{"chat":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}'

        self.gateway.proxy = proxy
        self.assertEqual(
            self.request(
                "/api/chats", {"id": "a" * 32, "mode": "secretary", "text": "Hello"}
            )[0],
            202,
        )
        self.assertIsNotNone(self.gateway.ticket())
        # The holder goes idle and stops polling; nothing else arrives.
        # The background pump still releases the finished slot on its own.
        self.gateway.pump_queue()
        self.assertIsNotNone(self.gateway.ticket())
        states["active"] = False
        self.gateway.pump_queue()
        self.assertIsNone(self.gateway.ticket())

    def test_queue_reconciliation_uses_transcript_independent_chat_status(self):
        first = {"id": "a" * 32, "mode": "secretary", "text": "First"}
        second = {"id": "b" * 32, "mode": "secretary", "text": "Second"}
        finished = False
        dispatched = []

        def proxy(user, host, path, method, raw, headers):
            if method == "GET":
                self.assertTrue(
                    path.endswith("/status"), "Queue attempted to load a transcript"
                )
                state = (
                    "idle"
                    if finished and path == "/api/chats/" + first["id"] + "/status"
                    else "running"
                )
                return 200, {}, json.dumps({"state": state}).encode()
            dispatched.append((user, json.loads(raw)["id"]))
            return 202, {}, b'{"accepted":true}'

        self.gateway.proxy = proxy
        self.gateway.chat_message(
            self.id, "gm.example.test", "/api/chats", json.dumps(first).encode(), {}
        )
        self.gateway.chat_message(
            self.other, "gm.example.test", "/api/chats", json.dumps(second).encode(), {}
        )
        self.assertEqual(dispatched, [(self.id, first["id"])])
        finished = True
        self.gateway.pump_queue()
        self.assertEqual(
            dispatched, [(self.id, first["id"]), (self.other, second["id"])]
        )
        self.assertEqual(self.gateway.ticket()["user"], self.other)
        self.assertEqual(self.gateway.queue_status(self.other)["queue"], [])

    def preflight_ticket(self):
        ticket = {
            "user": self.id,
            "host": "gm.example.test",
            "date": "2026-10-11",
            "kind": "gn",
            "job": "a" * 32,
        }
        with self.store.db() as db:
            db.execute(
                "INSERT INTO metadata VALUES (?,?)",
                ("generation", json.dumps(ticket, separators=(",", ":"))),
            )
        return ticket

    def test_preflight_yields_slot_and_dispatches_other_user_without_an_answer(self):
        self.preflight_ticket()
        waiting = {
            "user": self.other,
            "host": "gm.example.test",
            "chat": "b" * 32,
            "request": "b" * 32,
        }
        self.gateway._reserve_or_queue(
            "chat",
            waiting,
            "/api/chats",
            {"id": "b" * 32, "mode": "secretary", "text": "Hello"},
            "en",
        )

        def proxy(user, host, path, method, raw, headers):
            if method == "POST":
                return 202, {}, b'{"accepted":true}'
            return (
                200,
                {},
                json.dumps(
                    {"state": "waiting", "reservation_required": False}
                    if "/jobs/" in path
                    else {"state": "running"}
                ).encode(),
            )

        with patch.object(self.gateway, "proxy", side_effect=proxy) as calls:
            self.gateway.pump_queue()
        self.assertEqual(self.gateway.ticket(), waiting)
        self.assertEqual(
            sum(call.args[3] == "POST" for call in calls.call_args_list), 1
        )

    def test_waiting_native_session_and_unavailable_work_never_yield(self):
        ticket = self.preflight_ticket()
        for status, body in (
            (200, {"state": "waiting"}),
            (503, {"state": "waiting", "reservation_required": False}),
            (200, {"state": "uncertain", "reservation_required": False}),
        ):
            with patch.object(
                self.gateway,
                "proxy",
                return_value=(status, {}, json.dumps(body).encode()),
            ):
                self.gateway.reconcile_ticket()
            self.assertEqual(self.gateway.ticket(), ticket)

    def stuck_alice(self, backend):
        """Alice's chat holds the slot while Bob's waits; backend(user) answers status reads."""
        from goodmorning.security.briefing_gateway import SLOT_LIMIT

        self.sent, self.posts, self.now = [], [], 1_800_000_000
        self.gateway.notify = lambda user, kind, message, **options: self.sent.append(
            (user, kind, message)
        )

        def proxy(user, host, path, method, raw, headers):
            if method == "POST":
                self.posts.append((user, json.loads(raw)["id"]))
                if user == self.id and backend(user) == "lost":
                    raise TimeoutError("Reply lost")
                return 202, {}, b'{"accepted":true}'
            state = backend(user)
            if state == "down":
                raise ConnectionError("Backend unreachable")
            return 200, {}, json.dumps({"state": state}).encode()

        self.gateway.proxy = proxy
        clock = patch(
            "goodmorning.security.briefing_gateway.time.time", lambda: self.now
        )
        clock.start()
        self.addCleanup(clock.stop)
        try:
            self.gateway.chat_message(
                self.id,
                "gm.example.test",
                "/api/chats",
                json.dumps({"id": "a" * 32, "mode": "secretary", "text": "A"}).encode(),
                {},
            )
        except TimeoutError:
            pass
        self.gateway.chat_message(
            self.other,
            "gm.example.test",
            "/api/chats",
            json.dumps({"id": "b" * 32, "mode": "secretary", "text": "B"}).encode(),
            {},
        )
        self.now += SLOT_LIMIT - 1
        self.gateway.pump_queue()
        self.assertEqual(
            (self.gateway.ticket()["user"], self.posts),
            (self.id, [(self.id, "a" * 32)]),
        )
        self.now += 1
        self.gateway.pump_queue()
        self.gateway.pump_queue()
        # Bob goes ahead once; Alice's work is never sent again.
        self.assertEqual(self.posts, [(self.id, "a" * 32), (self.other, "b" * 32)])
        self.assertEqual(self.gateway.ticket()["user"], self.other)
        with self.store.db() as db:
            return self.gateway._read_list(db, "generation_overdue")

    def test_stuck_work_yields_slot_after_limit_and_is_announced_when_it_finishes(self):
        state = {"alice": "running"}
        overdue = self.stuck_alice(
            lambda user: state["alice"] if user == self.id else "running"
        )
        self.assertEqual([entry["ticket"]["chat"] for entry in overdue], ["a" * 32])
        ((user, kind, message),) = self.sent
        self.assertEqual(
            (user, kind, message["title"], message["tag"]),
            (
                self.id,
                "chat",
                "Your secretary is taking longer than usual",
                "chat-" + "a" * 32,
            ),
        )
        # The desk still shows Alice's work while it runs outside the slot.
        with patch.object(
            self.gateway,
            "proxy",
            return_value=(200, {}, b'{"mode":"secretary","state":"working"}'),
        ):
            self.assertEqual(
                self.gateway.activity(self.id)["activity"],
                [
                    {
                        "mode": "secretary",
                        "state": "working",
                        "url": "https://gm.example.test/chat?id=" + "a" * 32,
                    }
                ],
            )
        state["alice"] = "idle"
        self.gateway.pump_queue()
        self.gateway.pump_queue()
        self.assertEqual(
            [message["title"] for _, _, message in self.sent][1:],
            ["Your secretary replied"],
        )
        with self.store.db() as db:
            self.assertEqual(self.gateway._read_list(db, "generation_overdue"), [])

    def test_unreachable_work_yields_with_an_uncertain_notice_and_is_still_watched(
        self,
    ):
        overdue = self.stuck_alice(
            lambda user: "down" if user == self.id else "running"
        )
        ((_, _, message),) = self.sent
        self.assertEqual(
            message["title"], "Your secretary couldn’t confirm your request"
        )
        self.assertEqual(len(overdue), 1)

    def test_unconfirmed_dispatch_yields_with_an_uncertain_notice_and_is_not_replayed(
        self,
    ):
        overdue = self.stuck_alice(
            lambda user: "lost" if user == self.id else "running"
        )
        ((_, _, message),) = self.sent
        self.assertEqual(
            message["title"], "Your secretary couldn’t confirm your request"
        )
        self.assertEqual(
            overdue, []
        )  # Its status cannot prove what was delivered, so nothing announces a finish.

    def test_same_work_retaking_the_slot_is_no_longer_overdue(self):
        state = {"alice": "running"}
        self.stuck_alice(lambda user: state["alice"] if user == self.id else "running")
        self.gateway.clear_ticket(self.gateway.ticket())
        self.gateway.chat_message(
            self.id,
            "gm.example.test",
            "/api/chats/" + "a" * 32 + "/messages",
            json.dumps({"id": "c" * 32, "text": "More"}).encode(),
            {},
        )
        self.assertEqual(self.gateway.ticket()["chat"], "a" * 32)
        with self.store.db() as db:
            self.assertEqual(self.gateway._read_list(db, "generation_overdue"), [])

    def test_deployment_and_in_flight_reservations_never_expire(self):
        from goodmorning.security.briefing_gateway import SLOT_LIMIT

        start = 1_800_000_000
        for ticket, inflight in (
            ({"deployment": "release-1"}, False),
            (self.preflight_ticket(), True),
        ):
            encoded = json.dumps(ticket, separators=(",", ":"))
            with self.store.db() as db:
                db.execute(
                    "INSERT OR REPLACE INTO metadata VALUES (?,?)",
                    ("generation", encoded),
                )
                db.execute(
                    "INSERT OR REPLACE INTO metadata VALUES (?,?)",
                    ("generation_since", str(start)),
                )
            if inflight:
                self.gateway.generation_inflight.add(encoded)
            with patch(
                "goodmorning.security.briefing_gateway.time.time",
                lambda: start + 10 * SLOT_LIMIT,
            ):
                self.gateway.expire_ticket()
            self.assertEqual(self.gateway.ticket(), ticket)

    def test_reservation_from_before_slot_limits_starts_its_limit_on_first_check(self):
        from goodmorning.security.briefing_gateway import SLOT_LIMIT

        ticket = self.preflight_ticket()
        with (
            patch(
                "goodmorning.security.briefing_gateway.time.time", lambda: 1_800_000_000
            ),
            patch.object(self.gateway, "notify"),
        ):
            self.gateway.expire_ticket()
            self.assertEqual(self.gateway.ticket(), ticket)
            with (
                patch(
                    "goodmorning.security.briefing_gateway.time.time",
                    lambda: 1_800_000_000 + SLOT_LIMIT,
                ),
                patch.object(
                    self.gateway,
                    "proxy",
                    return_value=(200, {}, b'{"state":"running"}'),
                ),
            ):
                self.gateway.expire_ticket()
        self.assertIsNone(self.gateway.ticket())

    def test_reopening_existing_briefing_does_not_join_its_own_queue(self):
        ticket = self.preflight_ticket()
        with patch.object(
            self.gateway,
            "proxy",
            return_value=(200, {}, json.dumps({"job": ticket["job"]}).encode()),
        ) as proxy:
            status, _, raw = self.gateway.generate(
                self.id, ticket["host"], b'{"date":"2026-10-11","kind":"gn"}', {}
            )
        self.assertEqual(status, 202)
        self.assertEqual(json.loads(raw), {"job": ticket["job"]})
        proxy.assert_called_once()
        with self.store.db() as db:
            self.assertEqual(self.gateway._read_queue(db), [])

    def test_answer_queues_durably_then_reacquires_slot_before_dispatch(self):
        active = {
            "user": self.other,
            "host": "gm.example.test",
            "chat": "b" * 32,
            "request": "b" * 32,
        }
        with self.store.db() as db:
            db.execute(
                "INSERT INTO metadata VALUES (?,?)",
                ("generation", json.dumps(active, separators=(",", ":"))),
            )
        form = "preflight_" + "a" * 32
        path = "/api/jobs/" + ("a" * 32) + "/form/" + form + "/reply"
        raw = b'{"answer":{"completed":["none"],"details":"No other updates"}}'
        state = {"active": True, "answered": False}

        def proxy(user, host, path, method, body, headers):
            if method == "POST":
                self.assertTrue(self.gateway.ticket()["dispatching"])
                # A concurrent maintenance tick must not release an in-flight answer.
                self.gateway.reconcile_ticket()
                self.assertTrue(self.gateway.ticket()["dispatching"])
                state["answered"] = True
                return 200, {}, b'{"answered":true}'
            if "/chats/" in path:
                return (
                    200,
                    {},
                    json.dumps(
                        {"state": "running" if state["active"] else "idle"}
                    ).encode(),
                )
            return (
                200,
                {},
                json.dumps(
                    {"state": "running"}
                    if state["answered"]
                    else {
                        "state": "waiting",
                        "reservation_required": False,
                        "forms": [{"id": form}],
                        "date": "2026-10-11",
                        "kind": "gn",
                    }
                ).encode(),
            )

        with patch.object(self.gateway, "proxy", side_effect=proxy):
            for _ in range(2):
                status, _, response = self.gateway.input_reply(
                    self.id, "gm.example.test", path, raw, {}
                )
                self.assertEqual(status, 202)
                self.assertTrue(json.loads(response)["queued"])
            self.assertFalse(state["answered"])
            with self.store.db() as db:
                queue = self.gateway._read_queue(db)
                self.assertEqual(len(queue), 1)
                queue[0]["enqueued"] = 1
                self.gateway._write_queue(db, queue)
            reopened = Gateway(self.store, self.gateway.hosts, testing=True)
            with patch.object(reopened, "proxy", side_effect=proxy):
                self.assertEqual(
                    reopened.queue_status(self.id)["queue"][0]["work"], "reply"
                )
            state["active"] = False
            self.gateway.pump_queue()
            self.assertTrue(state["answered"])
            self.assertEqual(self.gateway.ticket()["job"], "a" * 32)
            self.assertNotIn("dispatching", self.gateway.ticket())

    def test_uncertain_answer_dispatch_keeps_reservation(self):
        form = "preflight_" + "a" * 32

        def proxy(user, host, path, method, raw, headers):
            if method == "POST":
                raise TimeoutError("Synthetic uncertain delivery")
            return (
                200,
                {},
                json.dumps(
                    {
                        "state": "waiting",
                        "reservation_required": False,
                        "forms": [{"id": form}],
                    }
                ).encode(),
            )

        with patch.object(self.gateway, "proxy", side_effect=proxy):
            with self.assertRaises(TimeoutError):
                self.gateway.input_reply(
                    self.id,
                    "gm.example.test",
                    "/api/jobs/" + ("a" * 32) + "/form/" + form + "/reply",
                    b'{"answer":{}}',
                    {},
                )
            self.gateway.pump_queue()
        self.assertTrue(self.gateway.ticket()["dispatching"])

    def test_native_question_waits_indefinitely_and_reply_resumes_original_session(
        self,
    ):
        from goodmorning.web.briefing_chat import Chats

        runtime = self.root / "synthetic-waiting-chat"
        runtime.mkdir()
        (runtime / "setup-consent.json").write_text("{}")
        chamber = MockChamber(runtime)
        chats = Chats(runtime, chamber)

        def proxy(user, host, path, method, raw, headers):
            if user == self.other:
                return 200, {}, b'{"state":"running"}'
            if method == "GET":
                return 200, {}, json.dumps(chats.status("a" * 32)).encode()
            if path == "/api/chats":
                value = chats.start(json.loads(raw))
            else:
                parts = path.split("/")
                value = chats.reply(parts[3], parts[4], parts[5], json.loads(raw))
            return 202, {}, json.dumps(value).encode()

        with (
            patch.object(self.gateway, "proxy", side_effect=proxy),
            patch("goodmorning.web.briefing_chat.threading.Thread", ImmediateThread),
        ):
            self.gateway.chat_message(
                self.id,
                "gm.example.test",
                "/api/chats",
                json.dumps(
                    {"id": "a" * 32, "mode": "secretary", "text": "Ask my city"}
                ).encode(),
                {},
            )
            original_session = chats.get("a" * 32)["session"]
            self.gateway.pump_queue()
            self.assertIsNone(self.gateway.ticket())
            # Long consideration and a viewer reload preserve the native question.
            reloaded = Chats(runtime, chamber)
            self.assertEqual(reloaded.status("a" * 32)["forms"][0]["id"], "form_city")
            self.assertEqual(chamber.replies, [])
            active = {
                "user": self.other,
                "host": "gm.example.test",
                "chat": "b" * 32,
                "request": "b" * 32,
            }
            self.gateway._reserve_or_queue(
                "chat",
                active,
                "/api/chats",
                {"id": "b" * 32, "mode": "secretary", "text": "Other work"},
                "en",
            )
            path = "/api/chats/" + ("a" * 32) + "/form/form_city/reply"
            status, _, raw = self.gateway.input_reply(
                self.id,
                "gm.example.test",
                path,
                b'{"answer":{"city":"London"},"page":"' + b"f" * 32 + b'"}',
                {},
            )
            self.assertEqual(status, 202)
            # A queued answer still tells its page which turn it becomes.
            from goodmorning.web.briefing_chat import answer_turn

            self.assertEqual(
                (
                    json.loads(raw)["queued"],
                    json.loads(raw)["turn"],
                    json.loads(raw)["owner"],
                ),
                (True, answer_turn("a" * 32, "form_city"), True),
            )
            # Another tab sending the same answer keeps the turn but owns none of its settings,
            # even if the line moves on right after the duplicate is found.
            reserve = self.gateway._reserve_or_queue

            def advancing(*args, **kwargs):
                result = reserve(*args, **kwargs)
                with self.store.db() as db:
                    saved = self.gateway._read_queue(db)
                    self.gateway._write_queue(db, [])
                advanced.append(saved)
                return result

            advanced = []
            self.gateway._reserve_or_queue = advancing
            for page, owner in ((b"e" * 32, False), (b"f" * 32, True)):
                _, _, again = self.gateway.input_reply(
                    self.id,
                    "gm.example.test",
                    path,
                    b'{"answer":{"city":"London"},"page":"' + page + b'"}',
                    {},
                )
                self.assertEqual(json.loads(again)["owner"], owner, page)
                with self.store.db() as db:
                    self.gateway._write_queue(
                        db, advanced[-1]
                    )  # Back in line for the next tab.
            self.gateway._reserve_or_queue = reserve
            self.assertEqual(chamber.replies, [])
            with self.store.db() as db:
                queue = self.gateway._read_queue(db)
                queue[0]["enqueued"] = 1
                self.gateway._write_queue(db, queue)
            self.gateway.clear_ticket(active)
            self.gateway.pump_queue()
            # The saved question's answer continues the same session as a new turn.
            sent = [body for action, body in chamber.calls if action == "session.send"][
                -1
            ]
            self.assertEqual(sent["sessionId"], original_session)
            self.assertIn(
                'User has answered your questions: "City"="London".', sent["prompt"]
            )
            self.assertEqual(len(chamber.sessions), 1)
            answered = chats.get("a" * 32)["turns"][-1]
            self.assertEqual(
                (answered["id"], answered["page"]),
                (
                    answer_turn("a" * 32, "form_city"),
                    hashlib.sha256(b"f" * 32).hexdigest(),
                ),
            )
            self.assertIsNone(self.gateway.ticket())  # The next permission also yields.
            permission = (
                "/api/chats/" + ("a" * 32) + "/permission/permission_setup/reply"
            )
            self.assertEqual(
                self.gateway.input_reply(
                    self.id, "gm.example.test", permission, b'{"decision":"once"}', {}
                )[0],
                202,
            )
            self.gateway.pump_queue()
            self.assertEqual(chats.status("a" * 32)["state"], "idle")
            self.assertIsNone(self.gateway.ticket())
            self.assertEqual(len(chamber.replies), 1)

    def test_uncertain_chat_reservation_is_preserved_on_invalid_duplicate(self):
        self.permanent()
        body = {"id": "a" * 32, "mode": "secretary", "text": "Hello"}
        self.gateway.proxy = lambda *args: (503, {}, b'{"state":"uncertain"}')
        self.assertEqual(self.request("/api/chats", body)[0], 503)
        ticket = self.gateway.ticket()
        self.gateway.proxy = lambda *args: (400, {}, b'{"error":"Invalid duplicate"}')
        self.assertEqual(
            self.request("/api/chats", {**body, "text": "Changed"})[0], 409
        )
        self.assertEqual(self.gateway.ticket(), ticket)

    def test_idle_chat_releases_reservation_before_next_request(self):
        self.permanent()
        self.gateway.proxy = lambda *args: (
            (200, {}, b'{"state":"idle"}')
            if args[3] == "GET"
            else (202, {}, b'{"chat":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}')
        )
        self.assertEqual(
            self.request(
                "/api/chats", {"id": "a" * 32, "mode": "initialize", "text": ""}
            )[0],
            202,
        )
        self.assertEqual(
            self.request(
                "/api/chats",
                {"id": "b" * 32, "mode": "secretary", "text": "Capture this task"},
            )[0],
            202,
        )
        self.assertEqual(self.gateway.ticket()["chat"], "b" * 32)

    def test_real_native_message_limit_releases_finished_and_waiting_chat(self):
        from goodmorning.web.briefing_chat import Chats

        runtime = self.root / "synthetic-secretary"
        runtime.mkdir()
        chats = Chats(runtime, MockChamber(runtime))

        def proxy(user, host, path, method, raw, headers):
            result = (
                chats.status(
                    path.split("/")[3], include_messages=not path.endswith("/status")
                )
                if method == "GET"
                else chats.start(json.loads(raw))
            )
            return 200 if method == "GET" else 202, {}, json.dumps(result).encode()

        self.gateway.proxy = proxy
        with patch("goodmorning.web.briefing_chat.threading.Thread", ImmediateThread):
            for identifier, mode in (
                ("a", "secretary"),
                ("b", "secretary"),
                ("c", "initialize"),
            ):
                body = {
                    "id": identifier * 32,
                    "mode": mode,
                    "text": "" if mode == "initialize" else "Synthetic capture",
                }
                self.assertEqual(
                    self.gateway.chat_message(
                        self.id,
                        "gm.example.test",
                        "/api/chats",
                        json.dumps(body).encode(),
                        {},
                    )[0],
                    202,
                )
            status, _, data = self.gateway.chat_message(
                self.other,
                "gm.example.test",
                "/api/chats",
                json.dumps(
                    {"id": "d" * 32, "mode": "secretary", "text": "Other request"}
                ).encode(),
                {},
            )
            self.assertEqual(status, 202)
            self.assertFalse(json.loads(data).get("queued", False))
            self.assertEqual(self.gateway.ticket()["chat"], "d" * 32)

    def test_public_release_check_does_not_touch_login_sessions(self):
        from goodmorning.web.release import release_info

        with self.store.db() as db:
            before = [tuple(row) for row in db.execute("SELECT * FROM sessions")]
        status, headers, data = self.request("/api/release")
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(data), release_info())
        self.assertEqual(headers["Cache-Control"], "public, no-cache")
        self.assertNotIn("Set-Cookie", headers)
        self.assertEqual(
            self.request("/api/release", headers={"If-None-Match": headers["ETag"]})[0],
            304,
        )
        with self.store.db() as db:
            self.assertEqual(
                [tuple(row) for row in db.execute("SELECT * FROM sessions")], before
            )

    def test_private_html_cache_is_bound_to_account_session_path_and_language(self):
        from goodmorning.web import language as ui

        self.permanent()
        html = "<html><head></head><body><p>Alice preserved content</p></body></html>"
        self.gateway.proxy = lambda user, *args: (
            200,
            {"Content-Type": "text/html"},
            html.encode(),
        )
        with patch.object(ui, "page", wraps=ui.page) as render:
            first = self.request("/chat")[2]
            second = self.request("/chat")[2]
            self.assertEqual(first, second)
            self.assertEqual(render.call_count, 1)
            self.assertIn(self.csrf.encode(), first)
            self.request("/gm")
            self.assertEqual(render.call_count, 2)
            self.store.website_language(self.id, "zh-CN")
            self.request("/chat")
            self.assertEqual(render.call_count, 3)
            anonymous, _ = self.store.anonymous("gm.example.test")
            session = self.store.session(anonymous, "gm.example.test")
            token, csrf, _ = self.store.login(
                "alice",
                "permanent-alice-secret1",
                "gm.example.test",
                "192.0.2.2",
                session,
            )
            previous = self.csrf
            self.cookie = COOKIE + "=" + token
            self.csrf = csrf
            content = self.request("/chat")[2]
            self.assertEqual(render.call_count, 4)
            self.assertIn(csrf.encode(), content)
            self.assertNotIn(previous.encode(), content)
            html = html.replace("preserved", "changed")
            self.request("/chat")
            self.assertEqual(render.call_count, 5)
        status, headers, _ = self.request("/chat", headers={"Accept-Encoding": "gzip"})  # noqa: RUF059
        self.assertEqual(headers["Cache-Control"], "no-store")
        self.assertNotIn("Content-Encoding", headers)
        self.request("/api/auth/logout", {})
        self.assertEqual(self.request("/chat")[0], 302)
        self.assertLessEqual(self.gateway.html_cache.size, 8 * 1024 * 1024)

    def test_chat_workspace_namespace_is_public_and_changes_between_logins(self):
        import hashlib

        self.permanent()
        backend_scope = "a" * 64
        source = (
            '<body><div data-config="{&quot;workspaceScope&quot;: &quot;'
            + backend_scope
            + '&quot;}"></div></body>'
        )
        self.gateway.proxy = lambda user, *args: (
            200,
            {"Content-Type": "text/html"},
            source.encode(),
        )

        def namespace():
            status, headers, content = self.request("/chat")
            self.assertEqual(status, 200)
            self.assertEqual(headers["Cache-Control"], "no-store")
            return re.search(rb"workspaceScope&quot;:\s*&quot;([a-f0-9]{64})", content)[
                1
            ].decode()

        first = namespace()
        self.assertEqual(
            first, hashlib.sha256(("chat-workspace:" + self.csrf).encode()).hexdigest()
        )
        self.assertNotIn(
            first, (backend_scope, self.csrf, self.cookie.split("=", 1)[1])
        )
        self.assertEqual(namespace(), first)
        self.request("/api/auth/logout", {})
        anonymous, _ = self.store.anonymous("gm.example.test")
        token, csrf, _ = self.store.login(
            "alice",
            "permanent-alice-secret1",
            "gm.example.test",
            "192.0.2.2",
            self.store.session(anonymous, "gm.example.test"),
        )
        self.cookie = COOKIE + "=" + token
        self.csrf = csrf
        self.assertNotEqual(namespace(), first)

    def test_unsupported_chat_mode_does_not_reserve_or_dispatch(self):
        self.permanent()
        count = len(self.received)
        self.assertEqual(
            self.request("/api/chats", {"id": "a" * 32, "mode": "gm", "text": ""})[0],
            400,
        )
        self.assertEqual(len(self.received), count)
        self.assertIsNone(self.gateway.ticket())

    def test_password_policy_is_enforced_without_browser_validation(self):
        session = self.login()
        self.csrf = session["csrf"]
        for value in ("abc12", "abcdef", "123456", "a1" + "x" * 31):
            self.assertEqual(
                self.request(
                    "/api/auth/password",
                    {"current": "temporary-alice-secret1", "replacement": value},
                )[0],
                400,
            )
            self.assertTrue(
                self.store.check_password("alice", "temporary-alice-secret1")
            )
        status, _, _ = self.request(
            "/api/auth/password",
            {"current": "temporary-alice-secret1", "replacement": "abcde1"},
        )
        self.assertEqual(status, 200)
        self.assertTrue(self.store.check_password("alice", "abcde1"))

    def test_widget_settings_change_only_on_the_users_tap_on_the_phone(self):
        from goodmorning.security import app_link, web_push
        from goodmorning.web import website_settings
        from goodmorning.web.chat_actions import read_changes

        chat, session = "c" * 32, "ses_widget"
        runtime = self.root / "alice-runtime"
        (runtime / "browser-chats").mkdir(parents=True)
        state = {"chat": "idle"}

        def turns(*items):
            (runtime / "browser-chats" / "chats.json").write_text(
                json.dumps(
                    {chat: {"id": chat, "session": session, "turns": list(items)}}
                )
            )

        def widget_turn(identifier, user=None, sender=None):
            # What app_chat sends: the gateway's own token for this account's turn, hashed.
            token = self.gateway.widget_page(user or self.id, chat, identifier)
            return {
                "id": identifier,
                "text": "Hi",  # Whatever the model chose, nothing changes without the tap.
                "accepted": 1.0,
                "source": "widget",
                "page": hashlib.sha256(token.encode()).hexdigest(),
                # As app_chat lists them with the message.
                "targets": self.gateway.widget_targets(user or self.id, sender),
            }

        def ask(setting, value):
            keys = len(website_settings.load(runtime)["requests"])
            receipt = website_settings.change(
                runtime, session, f"k{keys}", {"setting": setting, "value": value}
            )
            self.assertEqual(receipt["applies"], "user_tap")
            return receipt["id"]

        def proxy(user, host, path, method, raw, headers, **_):
            if method == "GET":
                messages = read_changes(runtime, session)[0]
                return (
                    200,
                    {},
                    json.dumps({"state": state["chat"], "messages": messages}).encode(),
                )
            seq = int(path.split("/")[-2])
            if path.endswith("/applied"):
                state["reports"] = state.get("reports", 0) + 1
            if path.endswith("/applied") and state.get("report"):
                return state["report"], {}, b"{}"
            try:
                if path.endswith("/applied"):
                    result = website_settings.applied(
                        runtime, chat, seq, json.loads(raw)
                    )
                else:
                    result = website_settings.claim(
                        runtime, chat, seq, json.loads(raw), state["chat"] == "idle"
                    )
            except ValueError as error:
                return 400, {}, json.dumps({"error": str(error)}).encode()
            return 200, {}, json.dumps(result).encode()

        def offered(latest=chat):
            # What the phone's sync shows as the row to tap, for the account's newest conversation.
            def read(path, internal=False):
                if path == "/api/app-chat":
                    return {
                        "chat": {
                            "id": latest,
                            "title": "T",
                            "active": 1.0,
                            "unread": False,
                        }
                    }
                if latest != chat:
                    return {"state": "idle", "messages": []}
                return json.loads(proxy(self.id, "", path, "GET", None, {})[2])

            return self.gateway.app_chat_summary(self.id, read).get("confirm")

        def tap(seq, user=None):
            return self.gateway.app_confirm(
                user or self.id, {"chat": chat, "seq": seq}
            )[0]

        def states():
            return [
                entry["state"] for entry in website_settings.changes(runtime, {session})
            ]

        self.gateway.proxy = proxy
        for user in (self.id, self.other):
            self.store.website_language(user, "en")

        # The widget's message carries only the gateway's token for this account's turn.
        sent = []
        self.gateway.chat_message = lambda *args, **kwargs: (
            sent.append(args) or (202, {}, b"{}")
        )
        self.gateway.app_chat(self.id, {"text": "Hi", "chat": chat, "id": "e" * 32})
        token = self.gateway.widget_page(self.id, chat, "e" * 32)
        self.assertEqual(json.loads(sent[0][3])["page"], token)
        self.assertNotEqual(token, self.gateway.widget_page(self.other, chat, "e" * 32))

        # Language on a "Hi" turn: offered as a row, never applied without the tap.
        turns(widget_turn("t1"))
        seq = ask("language", "zh-CN")
        self.assertEqual(
            offered(), {"seq": seq, "setting": "language", "name": "简体中文"}
        )
        self.assertEqual(self.store.website_language(self.id), "en")
        # Not while a reply runs; not from another account; then once; a replay changes nothing.
        state["chat"] = "running"
        self.assertEqual((offered(), tap(seq)), (None, 409))
        state["chat"] = "idle"
        self.assertEqual(tap(seq, user=self.other), 409)
        self.assertEqual(self.store.website_language(self.other), "en")
        self.assertEqual(self.store.website_language(self.id), "en")
        self.assertEqual(tap(seq), 200)
        self.assertEqual(self.store.website_language(self.id), "zh-CN")
        self.assertEqual((states()[-1], offered()), ("used", None))
        self.store.website_language(self.id, "en")
        # A replay writes nothing, but still shows the recorded success, as after a lost answer.
        self.assertEqual(tap(seq), 200)
        self.assertEqual(self.store.website_language(self.id), "en")

        # A turn tied to another account, or a forged token, never applies here.
        for forged in (
            widget_turn("t2", user=self.other),
            widget_turn("t2") | {"page": hashlib.sha256(b"x" * 32).hexdigest()},
        ):
            with self.subTest(forged=forged["page"][:8]):
                turns(forged)
                self.assertEqual(tap(ask("language", "zh-CN")), 409)
                self.assertEqual(self.store.website_language(self.id), "en")

        # Lapsed after ten minutes; voided by an interrupting message.
        turns(widget_turn("t3"))
        seq = ask("language", "zh-CN")
        with patch(
            "goodmorning.web.website_settings.time.time",
            return_value=time.time() + 11 * 60,
        ):
            self.assertEqual((offered(), tap(seq)), (None, 409))
        seq = ask("language", "zh-CN")
        website_settings.invalidate(runtime, chat, ["t3"])
        self.assertEqual((offered(), tap(seq)), (None, 409))
        self.assertEqual(self.store.website_language(self.id), "en")

        # A failed write records nothing: the row stays for another tap, and a sync never writes.
        turns(widget_turn("t5"))
        seq = ask("language", "zh-CN")
        with patch.object(
            self.store, "store_language", side_effect=OSError("disk full")
        ):
            self.assertEqual(tap(seq), 503)
        self.assertEqual(states()[-1], "applying")
        self.assertEqual(offered()["seq"], seq)
        self.assertEqual(self.store.website_language(self.id), "en")
        self.assertEqual(tap(seq), 200)
        self.assertEqual(
            (self.store.website_language(self.id), states()[-1]), ("zh-CN", "used")
        )
        self.store.website_language(self.id, "en")

        # A report the backend doesn't take is not "Done."; the change was written once and recorded,
        # so another tap only reports it, even after the user chose otherwise...
        # A busy settings lock once answered 400, like a refusal.
        for retry, code in (("tap", 400), ("tap", 503), ("sync", 500)):
            with self.subTest(retry=retry, code=code):
                seq = ask("language", "zh-CN")
                state["report"] = code
                self.assertEqual(tap(seq), 503)
                self.assertEqual(
                    (self.store.website_language(self.id), states()[-1]),
                    ("zh-CN", "applying"),
                )
                self.store.website_language(
                    self.id, "en"
                )  # The user switches back meanwhile.
                del state["report"]
                if retry == "tap":
                    self.assertEqual(tap(seq), 200)
                else:
                    # ...and so does a sync, even once a newer conversation is the one the phone shows.
                    self.assertIsNone(offered(latest="d" * 32))
                    # The tap confirm_retry asked for, after the sync settled it: still done.
                    self.assertEqual(tap(seq), 200)
                self.assertEqual(
                    (self.store.website_language(self.id), states()[-1]), ("en", "used")
                )

        # A report refused for good (its conversation is gone) never goes again; the change was made,
        # and no card is left to say otherwise, so it is "Done.".
        seq = ask("language", "zh-CN")
        state["report"] = 404
        self.assertEqual(tap(seq), 200)
        del state["report"]
        reports = state["reports"]
        self.assertIsNone(offered())
        self.assertEqual((tap(seq), state["reports"]), (200, reports))
        self.assertEqual(self.store.website_language(self.id), "zh-CN")
        self.store.website_language(self.id, "en")

        # A claim that lapses while its target is resolved writes nothing: the deadline is read again
        # just before the write.
        seq = ask("language", "zh-CN")
        clock, resolve = [time.time()], self.gateway.widget_change

        def slow(*args):
            found = resolve(*args)
            clock[0] += 11 * 60
            return found

        with (
            patch.object(self.gateway, "widget_change", slow),
            patch("goodmorning.security.briefing_gateway.time.time", lambda: clock[0]),
        ):
            self.assertEqual(tap(seq), 409)
        self.assertEqual(
            (self.store.website_language(self.id), states()[-1]), ("en", "failed")
        )

        # The same operation committed twice, as by a tap and a retry racing, writes once; and none
        # is written past its deadline, checked inside the write.
        seq = ask("language", "zh-CN")
        claimed = website_settings.claim(
            runtime,
            chat,
            seq,
            {
                "setting": "language",
                "page": self.gateway.widget_page(self.id, chat, "t5"),
                "tap": True,
            },
            True,
        ) | {"turn": "t5"}
        self.gateway.widget_commit(self.id, chat, claimed)
        self.store.website_language(self.id, "en")
        self.assertEqual(
            self.gateway.widget_commit(self.id, chat, claimed)["name"], "简体中文"
        )
        self.assertEqual(self.store.website_language(self.id), "en")
        late = self.gateway.widget_commit(
            self.id, chat, claimed | {"operation": "late", "deadline": time.time() - 1}
        )
        self.assertEqual(
            (late["name"], self.store.website_language(self.id)), (None, "en")
        )
        # A recorded failure is not changed on every tap.
        seq = ask("language", "zh-CN")
        claimed = website_settings.claim(
            runtime,
            chat,
            seq,
            {
                "setting": "language",
                "page": self.gateway.widget_page(self.id, chat, "t5"),
                "tap": True,
            },
            True,
        ) | {"turn": "t5"}
        self.gateway.widget_commit(
            self.id, chat, claimed | {"deadline": time.time() - 1}
        )
        # Even while its report waits on a busy backend: nothing changed, so another tap can't help.
        state["report"] = 503
        self.assertEqual([tap(seq), tap(seq)], [409, 409])
        del state["report"]
        offered()  # The sync reports it.
        self.assertEqual(
            (self.store.website_language(self.id), states()[-1]), ("en", "failed")
        )

        # Another device's notifications, and unlinking: only this account's single match.
        keys = {
            "p256dh": web_push.public_key(self.store),
            "auth": web_push.b64(b"0123456789abcdef"),
        }
        for user, endpoint, name in (
            (self.id, "x", "Work laptop"),
            (self.id, "y", "Home PC"),
            (self.other, "z", "Work laptop"),
        ):
            web_push.subscribe(
                self.store,
                user,
                {"endpoint": "https://fcm.googleapis.com/" + endpoint, "keys": keys},
                name,
            )

        def link(user, name):
            paired = app_link.pair(self.store, name)
            app_link.confirm(self.store, user, paired["code"])
            return app_link.claim(self.store, paired["secret"])

        for user, name in (
            (self.id, "Pixel 8"),
            (self.id, "Pixel 6"),
            (self.other, "Pixel 8"),
        ):
            link(user, name)
        turns(widget_turn("t4"))  # Lists the devices and phones added above.
        self.assertEqual(
            {
                key: [entry["name"] for entry in entries]
                for key, entries in self.gateway.widget_targets(self.id).items()
            },
            {"devices": ["Work laptop", "Home PC"], "phones": ["Pixel 8", "Pixel 6"]},
        )
        # A name the list doesn't hold is refused before anything is recorded.
        with self.assertRaisesRegex(ValueError, "^invalid_value"):
            ask("device_notifications_off", "Kitchen tablet")
        # Ambiguous by the time it would apply: given up as not changed, never left open.
        ambiguous = ask("device_notifications_off", "Home PC")
        web_push.subscribe(
            self.store,
            self.id,
            {"endpoint": "https://fcm.googleapis.com/w", "keys": keys},
            "Home PC",
        )
        self.assertIsNone(offered())
        self.assertEqual((states()[-1], tap(ambiguous)), ("failed", 409))
        seq = ask("device_notifications_off", "work LAPTOP")
        self.assertEqual(offered()["name"], "Work laptop")
        self.assertEqual(tap(seq), 200)
        self.assertEqual(
            [item["label"] for item in web_push.devices(self.store, self.id)],
            ["Home PC", "Home PC"],
        )
        self.assertEqual(len(web_push.devices(self.store, self.other)), 1)
        # A phone unlinked and another linked by the same name before the tap: the new one is kept.
        seq = ask("unlink_phone", "Pixel 8")
        old = app_link.links(self.store, self.id)[0]["id"]
        app_link.unlink(self.store, self.id, old)
        link(self.id, "Pixel 8")
        self.assertIsNone(offered())
        self.assertEqual((states()[-1], tap(seq)), ("failed", 409))
        self.assertEqual(
            sorted(item["label"] for item in app_link.links(self.store, self.id)),
            ["Pixel 6", "Pixel 8"],
        )
        turns(widget_turn("t6"))
        seq = ask("unlink_phone", "pixel 8")
        self.assertEqual(
            offered(), {"seq": seq, "setting": "unlink_phone", "name": "Pixel 8"}
        )
        self.assertEqual(
            len(app_link.links(self.store, self.id)), 2
        )  # Not before the tap.
        self.assertEqual(tap(seq), 200)
        self.assertEqual(
            [item["label"] for item in app_link.links(self.store, self.id)],
            ["Pixel 6"],
        )
        self.assertEqual(len(app_link.links(self.store, self.other)), 1)
        self.assertEqual(tap(seq), 200)  # A replay unlinks nothing more.
        self.assertEqual(len(app_link.links(self.store, self.id)), 1)

        # Unlinked, but the report not taken: the next sync reports the recorded result, though the
        # phone is gone now, and never says not changed. Names fold case as the helper does ("ß").
        link(self.id, "Straße")
        turns(widget_turn("t7"))
        seq = ask("unlink_phone", "STRASSE")
        state["report"] = 500
        self.assertEqual(tap(seq), 503)
        del state["report"]
        self.assertEqual(
            [item["label"] for item in app_link.links(self.store, self.id)],
            ["Pixel 6"],
        )
        self.assertIsNone(offered())
        self.assertEqual(states()[-1], "used")

        # The phone a request comes from is never "another device": it can't turn its own off.
        own = link(self.id, "Pixel 9")
        app_link.verify(self.store, own["token"], notifies=True)
        app_link.settings(self.store, self.id, own["id"], web_push.DEFAULTS)
        # Nor its Chrome subscription, when the app on it notifies through Chrome.
        web_push.subscribe(
            self.store,
            self.id,
            {"endpoint": "https://fcm.googleapis.com/v", "keys": keys},
            "Chrome on Pixel 9",
            link=own["id"],
        )
        turns(widget_turn("t8", sender=own["id"]))
        for name in ("Pixel 9", "Chrome on Pixel 9"):
            with self.assertRaisesRegex(ValueError, "^invalid_value"):
                ask("device_notifications_off", name)
        turns(widget_turn("t9"))  # From another phone, it is one to turn off.
        seq = ask("device_notifications_off", "Pixel 9")
        self.assertEqual(offered()["name"], "Pixel 9")

    def test_widget_commit_does_not_deadlock_when_widget_key_is_missing(self):
        with self.store.db() as db:
            db.execute("DELETE FROM metadata WHERE key='widget-settings-key'")
        entry = self.gateway.widget_commit(
            self.id,
            "c" * 32,
            {
                "operation": "op-missing-key",
                "seq": 1,
                "setting": "language",
                "value": "zh-CN",
                "target": None,
                "turn": "t1",
                "deadline": time.time() + 60,
            },
        )
        self.assertEqual(entry["name"], "简体中文")
        self.assertEqual(self.store.website_language(self.id), "zh-CN")

    def test_prune_account_caches_removes_dead_accounts_and_keeps_active(self):
        dead = "d" * 32
        self.gateway.dropped_backoff[self.id] = (100.0, 10)
        self.gateway.dropped_backoff[dead] = (100.0, 10)
        self.gateway.reminders[self.id] = (100.0, [])
        self.gateway.reminders[dead] = (100.0, [])
        self.gateway.briefing_checks[self.id] = (100.0, {})
        self.gateway.briefing_checks[dead] = (100.0, {})
        self.gateway.prune_account_caches()
        for mapping in (
            self.gateway.dropped_backoff,
            self.gateway.reminders,
            self.gateway.briefing_checks,
        ):
            self.assertIn(self.id, mapping)
            self.assertNotIn(dead, mapping)


if __name__ == "__main__":
    unittest.main()
