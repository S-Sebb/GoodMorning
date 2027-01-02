"""The account engine supervisor relays its socket to `opencode serve` and stops only when idle."""

import os
import socket
import sys
import tempfile
import textwrap
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch
from urllib.request import Request, urlopen

from support import TEMP_ROOT

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.security import briefing_runtime
from goodmorning.security.briefing_runtime import Supervisor

# A stand-in for `opencode serve`: it echoes its password, and reports a
# running session while the file named by its first argument exists.
FAKE = textwrap.dedent("""
    import json, os, sys
    from http.server import BaseHTTPRequestHandler, HTTPServer
    busy, port = sys.argv[1], int(sys.argv[sys.argv.index('--port')+1])
    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path == '/api/session/active':
                body = {'data': {'ses_a': {'type': 'running'}} if os.path.exists(busy) else {}}
            else:
                body = {'password': os.environ['OPENCODE_SERVER_PASSWORD']}
            data = json.dumps(body).encode()
            self.send_response(200); self.send_header('Content-Length', str(len(data))); self.end_headers()
            self.wfile.write(data)
        def log_message(self, *args): pass
    HTTPServer(('127.0.0.1', port), Handler).serve_forever()
""")


class SupervisorTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "fake.py").write_text(FAKE)
        self.busy = self.root / "busy"
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.addCleanup(self.listener.close)
        self.supervisor = Supervisor(
            self.listener,
            [sys.executable, str(self.root / "fake.py"), str(self.busy)],
            {},
            "synthetic-password",
            str(self.root),
            idle=0,
        )
        self.addCleanup(self.supervisor.stop)

    def get(self, path):
        import json

        with urlopen(
            Request(f"http://127.0.0.1:{self.listener.getsockname()[1]}{path}"),
            timeout=30,
        ) as response:
            return json.loads(response.read())

    def test_relays_to_the_password_protected_engine_and_stops_when_idle(self):
        result = {}
        runner = threading.Thread(
            target=lambda: result.setdefault("code", self.supervisor.run(check=0.1))
        )
        self.busy.touch()
        runner.start()
        self.assertEqual(self.get("/doc")["password"], "synthetic-password")
        # A running session, such as a parked question, keeps the engine up.
        runner.join(2)
        self.assertTrue(runner.is_alive())
        self.busy.unlink()
        runner.join(30)
        self.assertEqual(result["code"], 0)
        self.assertIsNotNone(self.supervisor.process.poll())


class SupervisorReadinessTests(unittest.TestCase):
    def start_supervisor(self, script, *args, idle=0):
        temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        fake = root / "fake.py"
        fake.write_text(textwrap.dedent(script))
        listener = socket.create_server(("127.0.0.1", 0))
        self.addCleanup(listener.close)
        supervisor = Supervisor(
            listener,
            [sys.executable, str(fake), *args],
            {},
            "synthetic-password",
            str(root),
            idle=idle,
        )
        self.addCleanup(supervisor.stop)
        return root, listener, supervisor

    def get(self, listener, path):
        import json

        with urlopen(
            Request(f"http://127.0.0.1:{listener.getsockname()[1]}{path}"),
            timeout=30,
        ) as response:
            return response.status, json.loads(response.read())

    def test_waits_for_api_info_200_before_relaying_clients(self):
        script = """
            import base64, json, os, sys
            from http.server import BaseHTTPRequestHandler, HTTPServer
            state = {'info_probes': 0}
            ready_after = int(sys.argv[1])
            port = int(sys.argv[sys.argv.index('--port') + 1])
            expected = 'Basic ' + base64.b64encode(
                ('opencode:' + os.environ['OPENCODE_SERVER_PASSWORD']).encode()
            ).decode()
            class Handler(BaseHTTPRequestHandler):
                def reply(self, status, body, headers=()):
                    data = json.dumps(body).encode()
                    self.send_response(status)
                    self.send_header('Content-Type', 'application/json')
                    for k, v in headers:
                        self.send_header(k, v)
                    self.send_header('Content-Length', str(len(data)))
                    self.end_headers()
                    self.wfile.write(data)
                def do_GET(self):
                    if self.path == '/api/info':
                        if self.headers.get('Authorization') != expected:
                            return self.reply(401, {'code': 'unauthorized'})
                        state['info_probes'] += 1
                        if state['info_probes'] < ready_after:
                            return self.reply(
                                503,
                                {'code': 'service_starting'},
                                [('Retry-After', '1')],
                            )
                        return self.reply(200, {
                            'version': '2.6.6',
                            'pid': os.getpid(),
                            'hostname': '127.0.0.1',
                            'urls': [f'http://127.0.0.1:{port}'],
                            'paths': {'home': '/tmp'},
                            'capabilities': {},
                        })
                    if state['info_probes'] < ready_after:
                        return self.reply(
                            503,
                            {'code': 'service_starting'},
                            [('Retry-After', '1')],
                        )
                    if self.path == '/api/session/active':
                        return self.reply(200, {'data': {}})
                    return self.reply(
                        200,
                        {'password': os.environ['OPENCODE_SERVER_PASSWORD'], 'probes': state['info_probes']},
                    )
                def log_message(self, *args): pass
            HTTPServer(('127.0.0.1', port), Handler).serve_forever()
        """
        _, listener, supervisor = self.start_supervisor(script, "5")
        result = {}
        runner = threading.Thread(
            target=lambda: result.setdefault("code", supervisor.run(check=0.1))
        )
        runner.start()
        status, body = self.get(listener, "/doc")
        self.assertEqual(status, 200)
        self.assertEqual(body["password"], "synthetic-password")
        self.assertGreaterEqual(body["probes"], 5)
        runner.join(30)
        self.assertEqual(result["code"], 0)
        self.assertIsNotNone(supervisor.process.poll())

    def test_fails_fast_when_api_info_returns_500(self):
        script = """
            import json, sys
            from http.server import BaseHTTPRequestHandler, HTTPServer
            port = int(sys.argv[sys.argv.index('--port') + 1])
            class Handler(BaseHTTPRequestHandler):
                def do_GET(self):
                    data = json.dumps({'code': 'service_failed'}).encode()
                    self.send_response(500)
                    self.send_header('Content-Type', 'application/json')
                    self.send_header('Content-Length', str(len(data)))
                    self.end_headers()
                    self.wfile.write(data)
                def log_message(self, *args): pass
            HTTPServer(('127.0.0.1', port), Handler).serve_forever()
        """
        _, _, supervisor = self.start_supervisor(script)
        started = time.monotonic()
        code = supervisor.run(check=0.1)
        elapsed = time.monotonic() - started
        self.assertEqual(code, 1)
        self.assertLess(elapsed, 5)
        self.assertIsNotNone(supervisor.process.poll())

    def test_fails_fast_when_api_info_returns_503_service_stopping(self):
        script = """
            import json, sys
            from http.server import BaseHTTPRequestHandler, HTTPServer
            port = int(sys.argv[sys.argv.index('--port') + 1])
            class Handler(BaseHTTPRequestHandler):
                def do_GET(self):
                    data = json.dumps({'code': 'service_stopping'}).encode()
                    self.send_response(503)
                    self.send_header('Content-Type', 'application/json')
                    self.send_header('Retry-After', '1')
                    self.send_header('Content-Length', str(len(data)))
                    self.end_headers()
                    self.wfile.write(data)
                def log_message(self, *args): pass
            HTTPServer(('127.0.0.1', port), Handler).serve_forever()
        """
        _, _, supervisor = self.start_supervisor(script)
        started = time.monotonic()
        code = supervisor.run(check=0.1)
        elapsed = time.monotonic() - started
        self.assertEqual(code, 1)
        self.assertLess(elapsed, 5)
        self.assertIsNotNone(supervisor.process.poll())

    def test_stop_during_wait_ready_exits_promptly(self):
        script = """
            import json, sys
            from http.server import BaseHTTPRequestHandler, HTTPServer
            port = int(sys.argv[sys.argv.index('--port') + 1])
            class Handler(BaseHTTPRequestHandler):
                def do_GET(self):
                    data = json.dumps({'code': 'service_starting'}).encode()
                    self.send_response(503)
                    self.send_header('Content-Type', 'application/json')
                    self.send_header('Retry-After', '1')
                    self.send_header('Content-Length', str(len(data)))
                    self.end_headers()
                    self.wfile.write(data)
                def log_message(self, *args): pass
            HTTPServer(('127.0.0.1', port), Handler).serve_forever()
        """
        _, _, supervisor = self.start_supervisor(script)
        timer = threading.Timer(0.2, supervisor.stop)
        timer.start()
        self.addCleanup(timer.cancel)
        started = time.monotonic()
        code = supervisor.run(check=0.1)
        elapsed = time.monotonic() - started
        self.assertEqual(code, 1)
        self.assertLess(elapsed, 5)
        self.assertIsNotNone(supervisor.process.poll())


class EngineEnvironmentTests(unittest.TestCase):
    def test_agent_python_is_the_server_interpreter(self):
        """Receipts tell agents to run `python ...`; it must be the interpreter with Pillow (#318)."""
        import json
        import os
        import shutil
        from unittest.mock import patch

        from goodmorning.security import briefing_runtime

        temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(temp.cleanup)
        volume = Path(temp.name)
        (volume / "engine.json").write_text(
            json.dumps({"chamberPort": 0, "uiPassword": "synthetic"})
        )
        # main() refuses root, and the server stage runs the suite as root.
        owner = volume.stat().st_uid
        if owner == 0:
            owner = 65534
            os.chown(volume, owner, -1)
        started = {}

        def supervisor(listener, command, env, *args):
            started["env"] = dict(env)
            return type(
                "Fake", (), {"run": lambda self: 0, "stop": lambda self: None}
            )()

        with (
            patch.dict(os.environ, {"USER": "synthetic"}),
            patch.object(sys, "argv", ["runtime", "--volume", str(volume), "engine"]),
            patch.object(briefing_runtime, "encrypted_mount", return_value=volume),
            patch.object(briefing_runtime.os, "chdir"),
            patch.object(briefing_runtime.os, "geteuid", return_value=owner),
            patch.object(briefing_runtime.socket, "create_server"),
            patch.object(briefing_runtime, "Supervisor", supervisor),
            patch.object(briefing_runtime.signal, "signal"),
            self.assertRaises(SystemExit),
        ):
            briefing_runtime.main()
        self.assertEqual(
            shutil.which("python", path=started["env"]["PATH"]),
            str(Path(sys.executable).parent / "python"),
        )


class ForeignRipgrepTests(unittest.TestCase):
    """A vault moved from another CPU keeps OpenCode's cached `rg`, which then fails (#347)."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name)
        self.rg = self.home / ".cache/opencode/bin/rg"
        self.rg.parent.mkdir(parents=True)
        host = patch.object(
            briefing_runtime.platform, "machine", return_value="aarch64"
        )
        host.start()
        self.addCleanup(host.stop)

    def cache(self, machine):
        self.rg.write_bytes(
            b"\x7fELF\x02\x01" + bytes(12) + machine.to_bytes(2, "little") + bytes(40)
        )

    def test_removes_an_x86_64_rg_on_an_arm_host(self):
        self.cache(62)
        briefing_runtime.drop_foreign_ripgrep(self.home)
        self.assertFalse(self.rg.exists())

    def test_keeps_a_matching_rg(self):
        self.cache(183)
        briefing_runtime.drop_foreign_ripgrep(self.home)
        self.assertTrue(self.rg.exists())

    def test_a_fifo_at_the_path_does_not_block(self):
        os.mkfifo(self.rg)
        check = threading.Thread(
            target=briefing_runtime.drop_foreign_ripgrep, args=(self.home,), daemon=True
        )
        check.start()
        check.join(5)
        if check.is_alive():
            # Free the blocked open so the thread can finish.
            os.close(os.open(self.rg, os.O_WRONLY | os.O_NONBLOCK))
            self.fail("drop_foreign_ripgrep blocked on a FIFO")
        self.assertTrue(self.rg.exists())

    def test_a_failed_removal_does_not_stop_the_engine(self):
        self.cache(62)
        with patch.object(Path, "unlink", side_effect=PermissionError("synthetic")):
            briefing_runtime.drop_foreign_ripgrep(self.home)
        self.assertTrue(self.rg.exists())


if __name__ == "__main__":
    unittest.main()
