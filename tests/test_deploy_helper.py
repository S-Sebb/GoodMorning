"""The deploy tools load without side effects and publish only public files."""

import importlib.util
import tarfile
import tempfile
import unittest
from pathlib import Path

from support import TEMP_ROOT

ROOT = Path(__file__).resolve().parents[1]


def load(name):
    spec = importlib.util.spec_from_file_location(
        name, ROOT / "deploy" / (name + ".py")
    )
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


helper = load("deploy_native")


class DeployHelperTests(unittest.TestCase):
    def test_archive_members_must_be_public_regular_files(self):
        def member(name, kind=tarfile.REGTYPE):
            item = tarfile.TarInfo(name)
            item.type = kind
            return item

        helper.check_members([member("src/goodmorning/cli.py"), member("LICENSE")])
        for bad in (
            [member("/etc/passwd")],
            [member("src/../../x")],
            [member(".github/workflows/validate.yml")],
            [member("src/.env")],
            [member("src/goodmorning/__pycache__/x.pyc")],
            [member("assets/readme/morning-tour.gif")],
            [member("skill-source/goodmorning.md")],
            [member("requirements/browser.txt")],
            [member("templates/profile.template.md")],
            [member("src/link", tarfile.SYMTYPE)],
            [member("LICENSE"), member("LICENSE")],
        ):
            with (
                self.subTest(bad=[item.name for item in bad]),
                self.assertRaises(AssertionError),
            ):
                helper.check_members(bad)

    def test_release_names_cannot_escape_the_release_directory(self):
        self.assertEqual(
            helper.release_path("20261015-ship-3a5b299"),
            helper.RELEASES / "20261015-ship-3a5b299",
        )
        for bad in (
            "../current",
            "20261015",
            "ship-3a5b299",
            "20261015-ship/../x",
            "20261015-Ship",
        ):
            with self.subTest(name=bad), self.assertRaises(ValueError):
                helper.release_path(bad)

    def test_engine_names_cannot_escape_the_engine_directory(self):
        self.assertEqual(
            helper.engine_path("opencode-2.1.4"), helper.ENGINES / "opencode-2.1.4"
        )
        for bad in (
            "current",
            "../opencode-2.1.4",
            "2.1.4",
            "2.5.2-2.1.4",
            "opencode-latest",
            "opencode-2.1.4/..",
            ".staging-opencode-2.1.4",
        ):
            with self.subTest(name=bad), self.assertRaises(ValueError):
                helper.engine_path(bad)

    def test_engines_start_on_demand_inside_the_capped_accounts_slice(self):
        account = (ROOT / "deploy/goodmorning-account@.service").read_text()
        self.assertNotIn("[Install]", account)
        self.assertIn(
            "Requires=goodmorning-engine.service goodmorning-vault@%i.service goodmorning-account@%i.socket",
            account,
        )
        self.assertIn(
            "Requires=goodmorning-account@%i.socket",
            (ROOT / "deploy/goodmorning-viewer@.service").read_text(),
        )
        for name in ("goodmorning-account@.service", "goodmorning-viewer@.service"):
            self.assertIn(
                "Slice=goodmorning-accounts.slice", (ROOT / "deploy" / name).read_text()
            )
        self.assertIn(
            "MemoryMax=", (ROOT / "deploy/goodmorning-accounts.slice").read_text()
        )
        socket = (ROOT / "deploy/goodmorning-account@.socket").read_text()
        self.assertIn("WantedBy=sockets.target", socket)
        # Ordered after its vault, so it must drop the default Before=sockets.target to start at boot.
        self.assertIn("DefaultDependencies=no", socket)
        # The slice and socket must be installed before the units that use them.
        self.assertLess(
            helper.UNITS.index("goodmorning-accounts.slice"),
            helper.UNITS.index("goodmorning-account@.service"),
        )
        self.assertLess(
            helper.UNITS.index("goodmorning-account@.socket"),
            helper.UNITS.index("goodmorning-account@.service"),
        )

    def test_engine_unit_mounts_only_root_owned_trees(self):
        unit = (ROOT / "deploy/goodmorning-engine.service").read_text()
        self.assertNotIn("/home/", unit)
        self.assertIn(
            "--bind /opt/goodmorning/engines/current/lib/node_modules /opt/goodmorning/engine/node_modules",
            unit,
        )
        self.assertIn("goodmorning-engine.service", helper.UNITS)

    def test_only_the_deployments_own_ticket_counts_as_idle(self):
        import json
        import sqlite3

        db = sqlite3.connect(":memory:")
        db.execute("CREATE TABLE metadata (key TEXT PRIMARY KEY, value TEXT)")
        own = {"deployment": "20261015-ship-3a5b299"}
        helper.require_no_work(db, own)
        db.execute("INSERT INTO metadata VALUES ('generation', ?)", (json.dumps(own),))
        helper.require_no_work(db, own)
        with self.assertRaises(helper.Busy):
            helper.require_no_work(db)
        db.execute(
            "UPDATE metadata SET value=? WHERE key='generation'",
            (json.dumps({"account": "x", "job": "y"}),),
        )
        with self.assertRaises(helper.Busy):
            helper.require_no_work(db, own)
        db.execute("DELETE FROM metadata")
        db.execute(
            "INSERT INTO metadata VALUES ('generation_waiting', ?)",
            (json.dumps([{"request": 1}]),),
        )
        helper.require_no_work(db, own)
        db.execute(
            "INSERT INTO metadata VALUES ('generation_queue', ?)",
            (json.dumps([{"request": 1}]),),
        )
        with self.assertRaises(helper.Busy):
            helper.require_no_work(db, own)

    def test_public_archive_contains_the_release_and_nothing_private(self):
        if not (ROOT / ".git").exists():
            self.skipTest("Deployment archives do not include Git metadata")
        release = load("release")
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            target = Path(directory) / "public.tar.gz"
            with self.assertRaises(release.Stop):
                release.build_archive("HEAD", target)
            dist = Path(directory) / "dist"
            dist.mkdir()
            (dist / "index.html").write_text("<!doctype html>", encoding="utf-8")
            (dist / "manifest.json").write_text("{}", encoding="utf-8")
            count = release.build_archive("HEAD", target, rune_app_dir=dist)
            first = target.read_bytes()
            release.build_archive("HEAD", target, rune_app_dir=dist)
            self.assertEqual(
                target.read_bytes(), first, "A rerun must rebuild the identical archive"
            )
            with tarfile.open(target) as archive:
                names = {item.name for item in archive.getmembers()}
        self.assertEqual(len(names), count)
        self.assertTrue(
            {
                Path(name).parts[0]
                for name in names
                if not name.startswith("rust/web-dist/app/")
            }
            <= helper.ALLOWED
        )
        self.assertIn("rust/web-dist/app/index.html", names)
        self.assertIn("rust/web-dist/app/manifest.json", names)
        for required in (
            "LICENSE",
            "AGENTS.md",
            "scripts/goodmorning.py",
            "deploy/deploy_native.py",
            ".opencode/agents/secretary.md",
            "assets/web/icons/app-32.png",
        ):
            self.assertIn(required, names)
        self.assertFalse(any(name.startswith("assets/readme/") for name in names))

    def test_public_archive_can_package_built_rune_web_bundle_only(self):
        if not (ROOT / ".git").exists():
            self.skipTest("Deployment archives do not include Git metadata")
        # Built static bundle under `rust/web-dist/app/` is allowed; Rust source files stay blocked.
        helper.check_members([tarfile.TarInfo("rust/web-dist/app/index.html")])
        for blocked in (
            "rust/Cargo.toml",
            "rust/crates/gm_core/src/lib.rs",
            "rust/web-dist/other.wasm",
        ):
            with self.assertRaises(AssertionError):
                helper.check_members([tarfile.TarInfo(blocked)])

        release = load("release")
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            dist = Path(directory) / "dist"
            (dist / "a1b2c3d4e5f60718").mkdir(parents=True)
            (dist / "index.html").write_text("<!doctype html>", encoding="utf-8")
            (dist / "manifest.json").write_text("{}", encoding="utf-8")
            (dist / "a1b2c3d4e5f60718" / "gm_web_bg.wasm.br").write_bytes(b"br")
            target = Path(directory) / "with-rune.tar.gz"
            release.build_archive("HEAD", target, rune_app_dir=dist)
            first = target.read_bytes()
            release.build_archive("HEAD", target, rune_app_dir=dist)
            self.assertEqual(target.read_bytes(), first)
            with tarfile.open(target) as archive:
                names = {item.name for item in archive.getmembers()}
        self.assertIn("rust/web-dist/app/index.html", names)
        self.assertIn("rust/web-dist/app/manifest.json", names)
        self.assertIn("rust/web-dist/app/a1b2c3d4e5f60718/gm_web_bg.wasm.br", names)
        self.assertFalse(any(name.startswith("rust/crates/") for name in names))

    def test_vault_service_uses_managed_python_for_start_and_stop(self):
        unit = (ROOT / "deploy/goodmorning-vault@.service").read_text(encoding="utf-8")
        self.assertIn("ExecStart=/opt/goodmorning/python/bin/python ", unit)
        self.assertIn("ExecStop=/opt/goodmorning/python/bin/python ", unit)
        self.assertNotIn("/usr/bin/python3", unit)

    def test_stage_cleans_up_temp_dir_on_failure_and_runs_all_three_plugin_test_suites(
        self,
    ):
        import io
        import sqlite3
        from types import SimpleNamespace
        from unittest.mock import patch

        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as tmp:
            base = Path(tmp)
            releases = base / "releases"
            accounts = base / "accounts"
            releases.mkdir()
            accounts.mkdir()
            archive = base / "release.tar.gz"
            with tarfile.open(archive, "w:gz") as tar:
                for rel, content in (
                    ("scripts/goodmorning.py", b"# entry\n"),
                    ("tests/run.py", b""),
                    ("tests/test_parked_reasoning.mjs", b""),
                    ("tests/test_no_execute.mjs", b""),
                    ("tests/test_session_title.mjs", b""),
                ):
                    info = tarfile.TarInfo(rel)
                    info.size = len(content)
                    tar.addfile(info, io.BytesIO(content))

            # 1. Failing python tests must remove temp staging dir and leave release/marker absent.
            with (
                patch.object(helper, "RELEASES", releases),
                patch.object(helper, "ACCOUNTS", accounts),
                patch.object(
                    helper.subprocess,
                    "run",
                    return_value=SimpleNamespace(
                        returncode=1, stderr="boom", stdout=""
                    ),
                ),
                self.assertRaisesRegex(RuntimeError, "Release tests failed"),
            ):
                helper.stage(archive, "20261015-ship-3a5b299")
            self.assertEqual(list(releases.iterdir()), [])
            self.assertEqual(list(accounts.iterdir()), [])

            # 2. Passing checks atomically promote release and run all 3 OpenCode plugin test suites.
            node_calls = []

            def fake_command(args, **kwargs):
                node_calls.append(args)
                return SimpleNamespace(stdout="# tests 16\n", stderr="")

            db_path = accounts / "accounts.sqlite"
            con = sqlite3.connect(db_path)
            con.close()

            with (
                patch.object(helper, "RELEASES", releases),
                patch.object(helper, "ACCOUNTS", accounts),
                patch.object(
                    helper.subprocess,
                    "run",
                    return_value=SimpleNamespace(
                        returncode=0, stderr="Ran 42 tests in 1.0s\nOK\n", stdout=""
                    ),
                ),
                patch.object(helper, "command", side_effect=fake_command),
                patch.object(helper, "require_schema"),
            ):
                helper.stage(archive, "20261015-ship-3a5b299")

            self.assertTrue((releases / "20261015-ship-3a5b299").is_dir())
            self.assertEqual(
                [p.name for p in releases.iterdir()], ["20261015-ship-3a5b299"]
            )
            self.assertTrue((accounts / "20261015-ship-3a5b299-staged.json").is_file())
            self.assertEqual(len(node_calls), 1)
            for suite in (
                "tests/test_parked_reasoning.mjs",
                "tests/test_no_execute.mjs",
                "tests/test_session_title.mjs",
            ):
                self.assertTrue(
                    any(arg.endswith(suite) for arg in node_calls[0]),
                    (suite, node_calls[0]),
                )

            # 3. Failed marker os.replace must roll back the newly promoted release so retry succeeds.
            retry_name = "20261016-ship-3a5b299"
            with (
                patch.object(helper, "RELEASES", releases),
                patch.object(helper, "ACCOUNTS", accounts),
                patch.object(
                    helper.subprocess,
                    "run",
                    return_value=SimpleNamespace(
                        returncode=0, stderr="Ran 42 tests in 1.0s\nOK\n", stdout=""
                    ),
                ),
                patch.object(helper, "command", side_effect=fake_command),
                patch.object(helper, "require_schema"),
                patch.object(
                    helper.os, "replace", side_effect=OSError("disk full on marker")
                ),
                self.assertRaisesRegex(OSError, "disk full"),
            ):
                helper.stage(archive, retry_name)
            self.assertFalse((releases / retry_name).exists())
            self.assertFalse((accounts / (retry_name + "-staged.json")).exists())

            with (
                patch.object(helper, "RELEASES", releases),
                patch.object(helper, "ACCOUNTS", accounts),
                patch.object(
                    helper.subprocess,
                    "run",
                    return_value=SimpleNamespace(
                        returncode=0, stderr="Ran 42 tests in 1.0s\nOK\n", stdout=""
                    ),
                ),
                patch.object(helper, "command", side_effect=fake_command),
                patch.object(helper, "require_schema"),
            ):
                helper.stage(archive, retry_name)
            self.assertTrue((releases / retry_name).is_dir())
            self.assertTrue((accounts / (retry_name + "-staged.json")).is_file())

    def test_validate_nginx_tests_candidate_without_touching_live_file_and_cleans_up(
        self,
    ):
        import subprocess
        from unittest.mock import patch

        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as tmp:
            conf_d = Path(tmp) / "conf.d"
            conf_d.mkdir()
            live = conf_d / "goodmorning.conf"
            live.write_bytes(b"# live config\n")
            tested_cmds = []

            def failing_nginx(args, **kwargs):
                tested_cmds.append(args)
                raise subprocess.CalledProcessError(1, args, stderr="syntax error")

            with (
                patch.object(helper, "NGINX", live),
                patch.object(helper, "command", side_effect=failing_nginx),
                self.assertRaises(subprocess.CalledProcessError),
            ):
                helper.validate_nginx(b"# broken candidate\n")
            self.assertEqual(live.read_bytes(), b"# live config\n")
            self.assertEqual(tested_cmds[0][:3], ["nginx", "-t", "-c"])
            self.assertNotIn("-p", tested_cmds[0])

            # best_effort logs non-zero exit code and stderr instead of silently ignoring failures.
            import io
            from contextlib import redirect_stderr
            from types import SimpleNamespace

            err_buf = io.StringIO()
            with (
                patch.object(
                    helper.subprocess,
                    "run",
                    return_value=SimpleNamespace(
                        returncode=1, stdout="", stderr="unit failed to start\n"
                    ),
                ),
                redirect_stderr(err_buf),
            ):
                res = helper.best_effort(
                    ["systemctl", "start", "goodmorning-gateway.service"]
                )
            self.assertEqual(res.returncode, 1)
            self.assertIn("exited 1", err_buf.getvalue())
            self.assertIn("unit failed to start", err_buf.getvalue())

            # replace_symlink cleans up unique temp symlink on failure and swaps cleanly on success.
            link = Path(tmp) / "current"
            target1 = Path(tmp) / "rel1"
            target2 = Path(tmp) / "rel2"
            target1.mkdir()
            target2.mkdir()
            helper.replace_symlink(link, target1)
            self.assertEqual(link.resolve(), target1.resolve())
            helper.replace_symlink(link, target2)
            self.assertEqual(link.resolve(), target2.resolve())
            self.assertEqual(
                [p.name for p in Path(tmp).iterdir() if p.name.startswith(".current.")],
                [],
            )

    def test_switch_validates_nginx_before_reserving_or_stopping_services(self):
        import json
        import sqlite3
        import subprocess
        from types import SimpleNamespace
        from unittest.mock import Mock, patch

        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as tmp:
            base = Path(tmp)
            releases = base / "releases"
            accounts = base / "accounts"
            engines = base / "engines"
            node_home = base / "node"
            releases.mkdir()
            accounts.mkdir()
            (engines / "opencode-2.1.4" / "lib" / "node_modules").mkdir(parents=True)
            (node_home / "bin").mkdir(parents=True)
            (node_home / "bin" / "node").write_text("")

            old_rel = releases / "20261014-ship-1111111"
            new_rel = releases / "20261015-ship-2222222"
            old_rel.mkdir()
            (new_rel / "deploy").mkdir(parents=True)
            nginx_src = new_rel / "deploy" / "nginx-goodmorning.conf"
            nginx_src.write_bytes(b"# invalid candidate\n")
            current = base / "current"
            current.symlink_to(old_rel)
            engine_current = engines / "current"
            engine_current.symlink_to("opencode-2.1.4")

            live_nginx = base / "goodmorning.conf"
            live_nginx.write_bytes(b"# healthy live config\n")
            hook = base / "hook"
            hook.write_text("#!/bin/sh\n")
            (accounts / "backends.json").write_text("{}")
            (accounts / "20261015-ship-2222222-staged.json").write_text(
                json.dumps(
                    {
                        "files": {
                            "deploy/nginx-goodmorning.conf": helper.digest(nginx_src)
                        },
                        "pythonTests": 1,
                        "nodeTests": 1,
                    }
                )
            )
            db_path = accounts / "accounts.sqlite"
            con = sqlite3.connect(db_path)
            con.execute(
                "CREATE TABLE users (id TEXT, name TEXT, salt BLOB, digest BLOB, revision INT, temporary INT, enabled INT)"
            )
            con.execute("CREATE TABLE metadata (key TEXT PRIMARY KEY, value TEXT)")
            con.execute(
                "INSERT INTO metadata VALUES ('maintenance', '{\"enabled\":true}')"
            )
            con.commit()
            con.close()

            fake_store = SimpleNamespace(db=lambda: sqlite3.connect(db_path))
            reserve_mock = Mock()
            cmd_mock = Mock()

            with (
                patch.object(helper, "RELEASES", releases),
                patch.object(helper, "ACCOUNTS", accounts),
                patch.object(helper, "CURRENT", current),
                patch.object(helper, "ENGINES", engines),
                patch.object(helper, "ENGINE_CURRENT", engine_current),
                patch.object(helper, "NODE_HOME", node_home),
                patch.object(helper, "NGINX", live_nginx),
                patch.object(helper, "HOOK", hook),
                patch.object(helper, "require_schema"),
                patch.object(helper, "provisioned", return_value=([], [])),
                patch.object(
                    helper,
                    "live_clients",
                    return_value=(fake_store, Mock(), {}, {}),
                ),
                patch.object(helper, "wait_idle", return_value=None),
                patch.object(helper, "reserve", reserve_mock),
                patch.object(helper, "command", cmd_mock),
                patch.object(
                    helper,
                    "validate_nginx",
                    side_effect=subprocess.CalledProcessError(1, ["nginx", "-t"]),
                ),
                self.assertRaises(subprocess.CalledProcessError),
            ):
                helper.switch("20261015-ship-2222222")

            reserve_mock.assert_not_called()
            cmd_mock.assert_not_called()
            self.assertEqual(live_nginx.read_bytes(), b"# healthy live config\n")


if __name__ == "__main__":
    unittest.main()
