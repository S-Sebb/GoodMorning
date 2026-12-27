"""Web Push storage, encryption and delivery rules with synthetic accounts and no network."""

import hashlib
import hmac
import json
import struct
import sys
import tempfile
import unittest
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from unittest.mock import patch
from urllib.request import Request

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.utils import encode_dss_signature
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
from support import TEMP_ROOT, QuickServer, serve

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.security import web_push
from goodmorning.security.briefing_accounts import Accounts

ENDPOINT = "https://fcm.googleapis.com/fcm/send/device-a"


def browser():
    """A synthetic browser subscription and the private values it would keep."""
    private = ec.generate_private_key(ec.SECP256R1())
    public = private.public_key().public_bytes(
        serialization.Encoding.X962, serialization.PublicFormat.UncompressedPoint
    )
    auth = b"0123456789abcdef"
    return private, {
        "endpoint": ENDPOINT,
        "expirationTime": None,
        "keys": {"p256dh": web_push.b64(public), "auth": web_push.b64(auth)},
    }


def decrypt(private, subscription, body):
    """The receiving side of RFC 8291, written independently of the sender."""
    salt, record_size, length = body[:16], *struct.unpack("!IB", body[16:21])
    sender, ciphertext = body[21 : 21 + length], body[21 + length :]
    receiver = web_push.unb64(subscription["keys"]["p256dh"])
    secret = private.exchange(
        ec.ECDH(), ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP256R1(), sender)
    )

    def hkdf(salt, ikm, info, size):
        return hmac.new(
            hmac.new(salt, ikm, hashlib.sha256).digest(), info + b"\x01", hashlib.sha256
        ).digest()[:size]

    ikm = hkdf(
        web_push.unb64(subscription["keys"]["auth"]),
        secret,
        b"WebPush: info\x00" + receiver + sender,
        32,
    )
    key = hkdf(salt, ikm, b"Content-Encoding: aes128gcm\x00", 16)
    nonce = hkdf(salt, ikm, b"Content-Encoding: nonce\x00", 12)
    plain = AESGCM(key).decrypt(nonce, ciphertext, None)
    assert record_size == 4096 and plain.endswith(b"\x02")
    return plain[:-1]


class WebPushTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.accounts = Accounts(Path(self.temp.name), testing=True, n=1024)
        self.alice = self.accounts.create("alice", "temporary-alice-secret1")
        self.bob = self.accounts.create("bob", "temporary-bob-secret1")

    def test_only_browser_push_services_and_valid_keys_are_accepted(self):
        _, subscription = browser()
        self.assertEqual(web_push.subscription(subscription)["endpoint"], ENDPOINT)
        for endpoint in (
            "http://fcm.googleapis.com/x",
            "https://evil.test/push",
            "https://fcm.googleapis.com.evil.test/x",
            "https://fcm.googleapis.com:8443/x",
            "https://user@fcm.googleapis.com/x",
            "https://:secret@fcm.googleapis.com/x",
            "https://127.0.0.1/x",
        ):
            with self.subTest(endpoint=endpoint), self.assertRaises(ValueError):
                web_push.subscription({**subscription, "endpoint": endpoint})
        for keys in (
            {"p256dh": "AAAA", "auth": subscription["keys"]["auth"]},
            {"p256dh": subscription["keys"]["p256dh"], "auth": "AAAA"},
            {},
        ):
            with self.subTest(keys=keys), self.assertRaises(ValueError):
                web_push.subscription({**subscription, "keys": keys})
        self.assertEqual(
            web_push.subscription(
                {
                    **subscription,
                    "endpoint": "https://updates.push.services.mozilla.com/wpush/v2/x",
                }
            )["endpoint"],
            "https://updates.push.services.mozilla.com/wpush/v2/x",
        )

    def test_only_the_subscribed_browser_can_read_the_payload(self):
        private, subscription = browser()
        body = web_push.encrypt(
            web_push.subscription(subscription), b'{"title":"Hello"}'
        )
        self.assertEqual(decrypt(private, subscription, body), b'{"title":"Hello"}')
        self.assertNotIn(b"Hello", body)
        stranger, _ = browser()
        with self.assertRaises(Exception):
            decrypt(stranger, subscription, body)

    def test_vapid_token_is_signed_by_the_published_key_for_the_push_service(self):
        header = web_push.vapid(self.accounts, ENDPOINT, "https://gm.example.test")
        token, key = header.removeprefix("vapid t=").split(", k=")
        self.assertEqual(key, web_push.public_key(self.accounts))
        head, claims, signature = token.split(".")
        values = json.loads(web_push.unb64(claims))
        self.assertEqual(
            (values["aud"], values["sub"]),
            ("https://fcm.googleapis.com", "https://gm.example.test"),
        )
        raw = web_push.unb64(signature)
        public = ec.EllipticCurvePublicKey.from_encoded_point(
            ec.SECP256R1(), web_push.unb64(key)
        )
        public.verify(
            encode_dss_signature(
                int.from_bytes(raw[:32], "big"), int.from_bytes(raw[32:], "big")
            ),
            (head + "." + claims).encode(),
            ec.ECDSA(hashes.SHA256()),
        )
        self.assertEqual(
            web_push.public_key(self.accounts), key
        )  # Created once, then reused.

    def test_each_device_keeps_its_own_validated_choices(self):
        _, subscription = browser()
        laptop = web_push.subscribe(
            self.accounts, self.alice, subscription, "Firefox on Linux"
        )
        phone = web_push.subscribe(
            self.accounts,
            self.alice,
            {**subscription, "endpoint": ENDPOINT + "-phone"},
            "Chrome on Android",
        )
        self.assertEqual(
            (laptop["settings"], laptop["device"]),
            (web_push.DEFAULTS, web_push.device(ENDPOINT)),
        )
        chosen = {**web_push.DEFAULTS, "chat": False, "lead": 30}
        web_push.settings(self.accounts, self.alice, laptop["device"], chosen)
        listed = {
            item["label"]: item["settings"]
            for item in web_push.devices(self.accounts, self.alice)
        }
        self.assertEqual(
            listed, {"Firefox on Linux": chosen, "Chrome on Android": web_push.DEFAULTS}
        )
        self.assertNotIn(
            ENDPOINT, json.dumps(web_push.devices(self.accounts, self.alice))
        )  # Endpoints stay private.
        # Subscribing again keeps the device's choices.
        self.assertEqual(
            web_push.subscribe(
                self.accounts, self.alice, subscription, "Firefox on Linux"
            )["settings"],
            chosen,
        )
        for bad in (
            {**chosen, "lead": 7},
            {**chosen, "lead": True},
            {**chosen, "chat": "no"},
            {**chosen, "extra": True},
            {"chat": False},
            {**chosen, "gm_time": "7:00"},
            {**chosen, "gn_time": "24:00"},
            {**chosen, "gm_time": "07:60"},
            {**chosen, "gm_time": None},
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                web_push.settings(self.accounts, self.alice, laptop["device"], bad)
        with self.assertRaises(ValueError):
            web_push.settings(
                self.accounts, self.bob, laptop["device"], chosen
            )  # Not Bob's device.
        for name in ("", "x" * 61, "bad\nname", None):
            with self.subTest(name=name), self.assertRaises(ValueError):
                web_push.subscribe(self.accounts, self.alice, subscription, name)
        web_push.unsubscribe(self.accounts, self.alice, identifier=phone["device"])
        self.assertEqual(
            [item["label"] for item in web_push.devices(self.accounts, self.alice)],
            ["Firefox on Linux"],
        )

    def test_devices_from_before_per_device_choices_start_from_the_account_choices(
        self,
    ):
        _, subscription = browser()
        older = {**web_push.DEFAULTS, "waiting": False, "lead": 60}
        with self.accounts.db() as db:
            db.execute(
                "INSERT INTO metadata VALUES (?,?)",
                (
                    "push:" + self.alice,
                    json.dumps(
                        {
                            "settings": older,
                            "subscriptions": [web_push.subscription(subscription)],
                        }
                    ),
                ),
            )
        self.assertEqual(
            web_push.devices(self.accounts, self.alice)[0]["settings"], older
        )
        self.assertEqual(
            web_push.subscribe(
                self.accounts,
                self.alice,
                {**subscription, "endpoint": ENDPOINT + "-new"},
                "Edge on Windows",
            )["settings"],
            older,
        )

    def test_devices_saved_before_briefing_reminders_get_them_at_the_default_times(
        self,
    ):
        _, subscription = browser()
        older = {
            key: value
            for key, value in web_push.DEFAULTS.items()
            if not key.startswith(("gm", "gn"))
        }
        with self.accounts.db() as db:
            db.execute(
                "INSERT INTO metadata VALUES (?,?)",
                (
                    "push:" + self.alice,
                    json.dumps(
                        {
                            "subscriptions": [
                                {
                                    **web_push.subscription(subscription),
                                    "settings": {**older, "chat": False},
                                }
                            ]
                        }
                    ),
                ),
            )
        chosen = web_push.devices(self.accounts, self.alice)[0]["settings"]
        self.assertEqual(
            {key: chosen[key] for key in ("gm", "gm_time", "gn", "gn_time", "chat")},
            {
                "gm": True,
                "gm_time": "07:00",
                "gn": True,
                "gn_time": "21:00",
                "chat": False,
            },
        )

    def test_a_shared_device_belongs_to_the_account_that_subscribed_last(self):
        _, subscription = browser()
        web_push.subscribe(self.accounts, self.alice, subscription, "Firefox on Linux")
        web_push.subscribe(self.accounts, self.alice, subscription, "Firefox on Linux")
        self.assertEqual(
            len(web_push.account(self.accounts, self.alice)["subscriptions"]), 1
        )
        web_push.subscribe(self.accounts, self.bob, subscription, "Firefox on Linux")
        self.assertEqual(
            web_push.account(self.accounts, self.alice)["subscriptions"], []
        )
        self.assertEqual(
            len(web_push.account(self.accounts, self.bob)["subscriptions"]), 1
        )
        web_push.unsubscribe(self.accounts, self.bob, ENDPOINT)
        self.assertEqual(web_push.account(self.accounts, self.bob)["subscriptions"], [])

    def test_delivery_respects_each_devices_kinds_and_forgets_expired_devices(self):
        private, subscription = browser()
        laptop = web_push.subscribe(
            self.accounts, self.alice, subscription, "Firefox on Linux"
        )
        quiet = web_push.subscribe(
            self.accounts,
            self.alice,
            {**subscription, "endpoint": ENDPOINT + "-quiet"},
            "Edge on Windows",
        )
        web_push.subscribe(
            self.accounts,
            self.alice,
            {**subscription, "endpoint": ENDPOINT + "-old"},
            "Chrome on Android",
        )
        web_push.settings(
            self.accounts,
            self.alice,
            quiet["device"],
            {**web_push.DEFAULTS, "briefing": False},
        )
        sent = []

        def post(request):
            sent.append(request)
            return 410 if request.full_url.endswith("-old") else 201

        with patch.object(web_push, "post", post):
            self.assertEqual(
                web_push.send(
                    self.accounts,
                    self.alice,
                    {"title": "Ready", "url": "/"},
                    kind="briefing",
                    ttl=60,
                    subject="https://gm.example.test",
                ),
                1,
            )
            self.assertEqual(
                sorted(item.full_url for item in sent), [ENDPOINT, ENDPOINT + "-old"]
            )
            sent.clear()
            self.assertEqual(
                web_push.send(
                    self.accounts,
                    self.alice,
                    {"title": "Soon"},
                    kind="events",
                    ttl=60,
                    subject="x",
                    only=quiet["device"],
                ),
                1,
            )
            self.assertEqual([item.full_url for item in sent], [ENDPOINT + "-quiet"])
        self.assertEqual(
            [item["label"] for item in web_push.devices(self.accounts, self.alice)],
            ["Firefox on Linux", "Edge on Windows"],
        )
        request = sent[0]
        self.assertEqual(
            (request.get_header("Ttl"), request.get_header("Content-encoding")),
            ("60", "aes128gcm"),
        )
        self.assertEqual(laptop["device"], web_push.device(ENDPOINT))

    def test_password_changes_and_admin_actions_remove_the_accounts_browser_subscriptions(
        self,
    ):
        _, subscription = browser()
        older = {**web_push.DEFAULTS, "waiting": False}
        with self.accounts.db() as db:
            db.execute(
                "INSERT INTO metadata VALUES (?,?)",
                ("push:" + self.alice, json.dumps({"settings": older})),
            )

        def subscribe():
            web_push.subscribe(
                self.accounts, self.alice, subscription, "Firefox on Linux"
            )
            web_push.subscribe(
                self.accounts,
                self.alice,
                {**subscription, "endpoint": ENDPOINT + "-tablet"},
                "Chrome on Android",
            )

        subscribe()
        web_push.subscribe(
            self.accounts,
            self.bob,
            {**subscription, "endpoint": ENDPOINT + "-bob"},
            "Edge on Windows",
        )
        host = "gm.example.test"
        anonymous, _ = self.accounts.anonymous(host)
        token, _, _ = self.accounts.login(
            "alice",
            "temporary-alice-secret1",
            host,
            "192.0.2.1",
            self.accounts.session(anonymous, host),
        )
        self.accounts.change_password(
            self.accounts.session(token, host),
            "temporary-alice-secret1",
            "permanent-alice-secret1",
            "192.0.2.1",
        )
        self.assertEqual(web_push.devices(self.accounts, self.alice), [])
        with patch.object(
            web_push, "post", lambda request: self.fail(request.full_url)
        ):
            self.assertEqual(
                web_push.send(
                    self.accounts,
                    self.alice,
                    {"title": "Ready"},
                    kind="chat",
                    ttl=60,
                    subject="x",
                ),
                0,
            )
        self.assertEqual(web_push.account(self.accounts, self.alice)["settings"], older)
        for name, action in (
            ("alice", {"temporary": "reset-alice-secret1"}),
            ("alice", {"new_name": "alicia"}),
            ("alicia", {"enabled": False}),
            ("alicia", {"enabled": True}),
        ):
            with self.subTest(action=action):
                subscribe()
                self.accounts.administer(name, **action)
                self.assertEqual(web_push.devices(self.accounts, self.alice), [])
        self.assertEqual(
            [item["label"] for item in web_push.devices(self.accounts, self.bob)],
            ["Edge on Windows"],
        )
        subscribe()  # Turning notifications on again works as before.
        self.assertEqual(
            [item["settings"] for item in web_push.devices(self.accounts, self.alice)],
            [older, older],
        )

    def test_reminders_are_sent_once(self):
        self.assertTrue(web_push.remembered(self.accounts, self.alice, "event@1"))
        self.assertFalse(web_push.remembered(self.accounts, self.alice, "event@1"))
        self.assertTrue(web_push.remembered(self.accounts, self.bob, "event@1"))

    def test_vapid_aud_strips_default_port_and_post_blocks_redirects(self):
        header = web_push.vapid(
            self.accounts,
            "https://fcm.googleapis.com:443/fcm/send/device-a",
            "https://gm.example.test",
        )
        token = header.removeprefix("vapid t=").split(", k=")[0]
        claims = json.loads(web_push.unb64(token.split(".")[1]))
        self.assertEqual(claims["aud"], "https://fcm.googleapis.com")

        seen = []

        class RedirectHandler(BaseHTTPRequestHandler):
            def do_POST(self):
                seen.append(self.path)
                self.send_response(302)
                self.send_header("Location", "/followed")
                self.end_headers()

            def do_GET(self):
                seen.append(self.path)
                self.send_response(200)
                self.end_headers()

            def log_message(self, *args):
                pass

        server = serve(QuickServer(("127.0.0.1", 0), RedirectHandler))
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        status = web_push.post(
            Request(
                f"http://127.0.0.1:{server.server_port}/push", data=b"x", method="POST"
            )
        )
        self.assertEqual(status, 302)
        self.assertEqual(seen, ["/push"])


if __name__ == "__main__":
    unittest.main()
