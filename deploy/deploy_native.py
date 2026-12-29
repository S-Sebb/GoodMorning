"""Guarded GoodMorning release helper, run as root on the server.

stage ARCHIVE NAME          Unpack, verify and test a release while the website stays live.
engine OPENCODE             Install and check an engine tree while the website stays live.
switch NAME [ENGINE]        With the website paused, wait for idle, then make a staged
                            release (and engine) live. Keeps previous releases,
                            credentials and private files.
ready NAME TICKET           Used by switch: start every engine and check idle with
                            release NAME's own session clients.

Exit status 3 means switch changed nothing because the website never became idle.
"""

import hashlib
import json
import os
import re
import secrets
import shutil
import sqlite3
import subprocess
import sys
import tarfile
import tempfile
import time
import traceback
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import Request, urlopen

BASE = Path("/srv/goodmorning/live")
ACCOUNTS = BASE / "accounts"
CURRENT = Path("/opt/goodmorning/current")
RELEASES = Path("/opt/goodmorning/releases")
PYTHON = "/opt/goodmorning/python/bin/python"
# Resolved now: during a rollback /opt/goodmorning/current changes under a running helper.
HELPER = Path(__file__).resolve()
NODE = "/opt/goodmorning/engine/bin/node"
NODE_HOME = Path("/opt/goodmorning/node")
ENGINES = Path("/opt/goodmorning/engines")
ENGINE_CURRENT = ENGINES / "current"
ENGINE_MOUNT = Path("/opt/goodmorning/engine/node_modules")
REGISTRY = "https://registry.npmjs.org"
HOST = "gm.love765.me"
ALLOWED = frozenset(
    {
        ".gitignore",
        ".opencode",
        "LICENSE",
        "README.md",
        "AGENTS.md",
        "scripts",
        "src",
        "assets",
        "integrations",
        "vendor",
        "docs",
        "deploy",
        "tests",
    }
)
# Built Rune Web WASM static bundle staged under `rust/web-dist/app/`; Rust source trees stay out.
ALLOWED_PREFIXES = (("rust", "web-dist", "app"),)
EXCLUDED = (("assets", "readme"),)
UNITS = (
    "goodmorning-accounts.slice",
    "goodmorning-account@.socket",
    "goodmorning-account@.service",
    "goodmorning-viewer@.service",
    "goodmorning-gateway.service",
    "goodmorning-vault@.service",
    "goodmorning-engine.service",
    "goodmorning-maintenance-boot.service",
)
# Enabled on every switch.
MAINTENANCE_UNITS = ("goodmorning-maintenance-boot.service",)
# The server's own routine replaced GoodMorning's daily timer; each switch removes it if present.
# The timer comes first: it is the only one enabled.
OBSOLETE_UNITS = ("goodmorning-maintenance.timer", "goodmorning-maintenance.service")
NGINX = Path("/etc/nginx/conf.d/goodmorning.conf")
HOOK = Path("/etc/letsencrypt/renewal-hooks/deploy/goodmorning-reload-nginx")
SCHEMA = {
    "users": {"id", "name", "salt", "digest", "revision", "temporary", "enabled"},
    "sessions": {
        "hash",
        "user_id",
        "revision",
        "csrf",
        "host",
        "created",
        "touched",
        "expires",
        "remembered",
    },
    "attempts": {"key", "started", "count"},
    "metadata": {"key", "value"},
}
IDLE_TIMEOUT = 600
NOT_IDLE = 3


class Busy(Exception):
    """Work is still running; nothing has changed yet."""


def command(args, timeout=90, **kwargs):
    return subprocess.run(
        args, check=True, capture_output=True, text=True, timeout=timeout, **kwargs
    )


def best_effort(args, timeout=90, **kwargs):
    """Run a rollback command without raising, logging non-zero exit or subprocess errors."""
    try:
        result = subprocess.run(
            args, check=False, capture_output=True, text=True, timeout=timeout, **kwargs
        )
    except (OSError, subprocess.SubprocessError) as error:
        print(f"rollback step failed ({args!r}): {error}", file=sys.stderr)
        return None
    if result.returncode != 0:
        detail = (result.stderr or result.stdout or "").strip()
        print(
            f"rollback step exited {result.returncode} ({args!r}): {detail}",
            file=sys.stderr,
        )
    return result


def replace_symlink(target, link_to):
    """Atomically replace symlink `target` using a unique temporary symlink with cleanup."""
    pointer = target.with_name(
        f".{target.name}.switch-{os.getpid()}-{secrets.token_hex(6)}"
    )
    replaced = False
    try:
        pointer.symlink_to(link_to)
        pointer.replace(target)
        replaced = True
    finally:
        if not replaced:
            pointer.unlink(missing_ok=True)


def write_text_atomic(target, text, mode=0o644):
    """Atomically write UTF-8 text to `target` using a unique temporary file in its directory."""
    fd, tmp_name = tempfile.mkstemp(prefix=f".{target.name}.tmp-", dir=target.parent)
    tmp = Path(tmp_name)
    replaced = False
    try:
        os.fchmod(fd, mode)
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            fd = -1
            handle.write(text)
            handle.flush()
            os.fsync(handle.fileno())
        tmp.replace(target)
        replaced = True
    finally:
        if fd >= 0:
            os.close(fd)
        if not replaced:
            tmp.unlink(missing_ok=True)


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def release_path(name):
    if not re.fullmatch(r"\d{8}-[a-z0-9]+(?:-[a-z0-9]+)*", name):
        raise ValueError("Release names look like YYYYMMDD-ship-<short hash>")
    return RELEASES / name


def marker_path(name):
    return ACCOUNTS / (name + "-staged.json")


def is_allowed(path):
    return path.parts[0] in ALLOWED or any(
        path.parts[: len(prefix)] == prefix for prefix in ALLOWED_PREFIXES
    )


def is_excluded(path):
    return any(path.parts[: len(prefix)] == prefix for prefix in EXCLUDED)


def check_members(members):
    """Only regular public files; the archive filter must already have run."""
    names = [item.name for item in members]
    assert len(set(names)) == len(names), "Duplicate archive members"
    for item in members:
        path = Path(item.name)
        assert item.isfile() and not path.is_absolute() and ".." not in path.parts, (
            "Unsafe archive member"
        )
        assert (
            is_allowed(path)
            and "__pycache__" not in path.parts
            and not is_excluded(path)
        ), "Non-public archive member"
        assert not path.name.startswith(".env"), "Environment file in archive"


def read_db():
    return sqlite3.connect(
        "file:" + str(ACCOUNTS / "accounts.sqlite") + "?mode=ro", uri=True
    )


def metadata(db, key):
    row = db.execute("SELECT value FROM metadata WHERE key=?", (key,)).fetchone()
    return json.loads(row[0]) if row else None


def require_schema(db):
    assert db.execute("PRAGMA quick_check").fetchone()[0] == "ok"
    for table, columns in SCHEMA.items():
        assert {
            row[1] for row in db.execute("PRAGMA table_info(" + table + ")")
        } == columns, "Live schema needs explicit review"


def require_paused(db):
    assert (metadata(db, "maintenance") or {}).get("enabled") is True, (
        "Deployment requires an enabled website pause"
    )


def require_no_work(db, own=None):
    """Any reservation but this deployment's own ticket means work is running. Requests paused on a
    saved question hold no engine state, so they never block; check_idle still catches open engine input."""
    if metadata(db, "generation") not in (None, own):
        raise Busy("A reservation is held")
    if metadata(db, "generation_queue") not in (None, []):
        raise Busy("Queued requests are waiting")


def provisioned():
    """Enabled logins split into those with a private backend and those without one."""
    with read_db() as db:
        enabled = [
            row[0]
            for row in db.execute("SELECT id FROM users WHERE enabled=1 ORDER BY id")
        ]
    registry = json.loads((ACCOUNTS / "backends.json").read_text())
    for identifier in enabled:
        assert re.fullmatch("[a-f0-9]{32}", identifier)
    return [i for i in enabled if i in registry], [
        i for i in enabled if i not in registry
    ]


def live_clients(release, identifiers):
    """Accounts store, gateway, engine configs and session clients from RELEASE's own code.
    The clients only inspect sessions; they never dispatch."""
    sys.path.insert(0, str(release / "src"))
    from goodmorning.security.briefing_accounts import Accounts
    from goodmorning.security.briefing_gateway import Gateway
    from goodmorning.security.briefing_runtime import LocalBridge

    store = Accounts(ACCOUNTS)
    configs = {
        identifier: json.loads((BASE / identifier / "engine.json").read_text())
        for identifier in identifiers
    }
    bridges = {
        identifier: LocalBridge(
            "http://127.0.0.1:" + str(config["chamberPort"]),
            str(release),
            config["uiPassword"],
        )
        for identifier, config in configs.items()
    }
    return store, Gateway(store, {HOST: "gm"}), configs, bridges


def active_unit(unit):
    return (
        subprocess.run(
            ["systemctl", "is-active", "--quiet", unit], timeout=10
        ).returncode
        == 0
    )


def check_idle(store, bridges, ticket):
    """Raise Busy unless the website is paused and no account has running work or pending input."""
    with store.db() as db:
        require_paused(db)
        require_no_work(db, ticket)
    for identifier, bridge in bridges.items():
        # A stopped engine has no running session or open question; asking would start it.
        if not active_unit(f"goodmorning-account@{identifier}.service"):
            continue
        active = bridge.request("/api/session/active")
        if active.get("data", active):
            raise Busy("An account has an active session")
        sessions = set()
        for registry_file in ("browser-jobs/jobs.json", "browser-chats/chats.json"):
            path = BASE / identifier / "secretary" / registry_file
            if path.is_file():
                sessions.update(
                    item["session"]
                    for item in json.loads(path.read_text()).values()
                    if item.get("session")
                )
        for session in sessions:
            if (
                bridge.control("session.status", sessionId=session)["sessionStatus"][
                    "type"
                ]
                != "idle"
            ):
                raise Busy("A session is busy")
            if bridge.pending(session) != ([], []):
                raise Busy("Pending owner input prevents deployment")


def wait_idle(idle, timeout):
    """None once idle() passes, else the last reason it was busy when timeout ran out."""
    deadline = time.monotonic() + timeout
    while True:
        try:
            idle()
            return None
        except Busy as error:
            if time.monotonic() >= deadline:
                return str(error)
            time.sleep(5)


def reserve(store, ticket):
    """Take the single work reservation so nothing new starts; Busy if work holds it."""
    with store.db() as db:
        db.execute("BEGIN IMMEDIATE")
        require_paused(db)
        require_no_work(db)
        db.execute(
            "INSERT INTO metadata VALUES (?,?)",
            ("generation", json.dumps(ticket, separators=(",", ":"))),
        )


def stage(archive, name):
    """Safe while live: writes only the new release directory and a private marker."""
    release = release_path(name)
    archive_hash = digest(archive)
    marker = marker_path(name)
    if release.exists():
        staged = json.loads(marker.read_text()) if marker.is_file() else {}
        assert staged.get("archive") == archive_hash, "Never overwrite a release"
        print(json.dumps({"release": str(release), "alreadyStaged": True}))
        return
    staging = Path(
        tempfile.mkdtemp(prefix=f".{release.name}.staging-", dir=release.parent)
    )
    marker_tmp = None
    promoted = False
    try:
        staging.chmod(0o755)
        with tarfile.open(archive) as source:
            members = source.getmembers()
            check_members(members)
            source.extractall(staging, filter="data")
            files = {
                item.name: hashlib.sha256(source.extractfile(item).read()).hexdigest()
                for item in members
            }
        for name_, value in files.items():
            assert digest(staging / name_) == value, (
                "Extracted file differs from the archive"
            )
            (staging / name_).chmod(0o644)
        assert {p.name for p in (staging / "scripts").iterdir()} == {"goodmorning.py"}
        env = dict(os.environ, PYTHONDONTWRITEBYTECODE="1")
        python = subprocess.run(
            [PYTHON, "-B", "tests/run.py"],
            cwd=staging,
            env=env,
            capture_output=True,
            text=True,
            timeout=900,
        )
        if python.returncode:
            raise RuntimeError("Release tests failed: " + python.stderr[-5000:])
        node = command(
            [
                NODE,
                "--test",
                "--test-reporter=tap",
                str(staging / "tests/test_parked_reasoning.mjs"),
                str(staging / "tests/test_no_execute.mjs"),
                str(staging / "tests/test_session_title.mjs"),
            ],
            cwd=staging,
        )
        with read_db() as db:
            require_schema(db)
        result = {
            "archive": archive_hash,
            "files": files,
            "pythonTests": int(re.search(r"Ran (\d+) tests", python.stderr)[1]),
            "nodeTests": int(re.search(r"# tests (\d+)", node.stdout)[1]),
        }
        marker_payload = json.dumps(result)
        fd, marker_tmp_name = tempfile.mkstemp(
            prefix=f".{marker.name}.tmp-", dir=marker.parent
        )
        marker_tmp = Path(marker_tmp_name)
        os.fchmod(fd, 0o600)
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            handle.write(marker_payload)
        staging.rename(release)
        promoted = True
        os.replace(marker_tmp, marker)
        marker_tmp = None
    except Exception:
        if promoted and release.exists():
            shutil.rmtree(release, ignore_errors=True)
        shutil.rmtree(staging, ignore_errors=True)
        if marker_tmp is not None and marker_tmp.exists():
            marker_tmp.unlink(missing_ok=True)
        raise
    print(
        json.dumps(
            {
                "release": str(release),
                "publicFiles": len(files),
                "pythonTests": result["pythonTests"],
                "nodeTests": result["nodeTests"],
            }
        )
    )


def engine_path(name):
    if not re.fullmatch(r"opencode-\d+\.\d+\.\d+", name):
        raise ValueError(
            "Engine names look like opencode-<version>, such as opencode-2.1.4"
        )
    return ENGINES / name


def engine_version(modules):
    """The OpenCode version an engine tree really contains."""
    return (
        command([str(modules / "@opencode/cli/bin/opencode.exe"), "--version"])
        .stdout.strip()
        .removeprefix("opencode v")
    )


def stage_engine(opencode):
    """Safe while live: installs one new engine tree beside the live one.

    npm runs as nobody, and only @opencode/cli's install script runs: it links
    the binary that suits this CPU. Root owns the result. Keeps only the live
    tree and the new one; an older tree is never the rollback target.
    """
    name = "opencode-" + opencode
    target = engine_path(name)
    modules = target / "lib/node_modules"
    live = ENGINE_CURRENT.resolve() if ENGINE_CURRENT.exists() else None
    if not target.exists():
        ENGINES.mkdir(mode=0o755, exist_ok=True)
        temporary = ENGINES / (".staging-" + name)
        shutil.rmtree(temporary, ignore_errors=True)
        temporary.mkdir(mode=0o755)
        try:
            shutil.chown(temporary, "nobody", "nogroup")
            env = {
                "PATH": str(NODE_HOME / "bin") + ":/usr/bin:/bin",
                "HOME": str(temporary / ".cache"),
                "npm_config_cache": str(temporary / ".cache"),
                "npm_config_update_notifier": "false",
            }
            command(
                [
                    str(NODE_HOME / "bin/npm"),
                    "install",
                    "--global",
                    "--prefix",
                    str(temporary),
                    "--registry",
                    REGISTRY,
                    "--allow-scripts=@opencode/cli",
                    "--no-audit",
                    "--no-fund",
                    f"@opencode/cli@{opencode}",
                ],
                timeout=900,
                env=env,
                cwd=temporary,
                user="nobody",
                group="nogroup",
            )
            shutil.rmtree(temporary / ".cache")
            command(["chown", "-R", "root:root", str(temporary)])
            assert engine_version(temporary / "lib/node_modules") == opencode, (
                "Installed engine version differs"
            )
            # Agents reach the tree only through the read-only mount of this directory.
            shutil.chown(temporary / "lib/node_modules", "root", "goodmorning-engine")
            (temporary / "lib/node_modules").chmod(0o750)
            temporary.rename(target)
        except Exception:
            shutil.rmtree(temporary, ignore_errors=True)
            raise
    assert engine_version(modules) == opencode, "Engine tree changed after staging"
    for path in ENGINES.iterdir():
        if (
            path.is_dir()
            and not path.is_symlink()
            and not path.name.startswith(".")
            and path not in (target, live)
        ):
            shutil.rmtree(path)
    print(json.dumps({"engine": name, "live": live.name if live else None}))


def install(source, target, backup):
    """Copy only when different; return whether the target changed. A new target
    has no rollback copy, so rollback removes it."""
    if target.is_file() and target.read_bytes() == source.read_bytes():
        return False
    if target.exists():
        shutil.copy2(target, backup / target.name)
    shutil.copy2(source, target)
    return True


def validate_nginx(data):
    """Validate candidate nginx config in a temporary directory before modifying live NGINX."""
    with tempfile.TemporaryDirectory(prefix="goodmorning-nginx-test-") as tmp_dir:
        tmp_root = Path(tmp_dir)
        tmp_conf_d = tmp_root / "conf.d"
        tmp_conf_d.mkdir(mode=0o755)
        candidate = tmp_conf_d / NGINX.name
        candidate.write_bytes(data)
        if NGINX.parent.is_dir():
            for existing in NGINX.parent.glob("*.conf"):
                if existing.name == NGINX.name:
                    continue
                (tmp_conf_d / existing.name).symlink_to(existing)
        main_conf = Path("/etc/nginx/nginx.conf")
        test_conf = tmp_root / "nginx.conf"
        # Mirror sibling entries (snippets, modules-enabled, sites-enabled, ...) so relative
        # includes resolve under `-c <tmp_root>/nginx.conf` without passing `-p /etc/nginx`,
        # which would break nginx's compiled-in module prefix.
        if main_conf.parent.is_dir():
            for entry in main_conf.parent.iterdir():
                if entry.name in (main_conf.name, NGINX.parent.name):
                    continue
                target = tmp_root / entry.name
                if not target.exists() and not target.is_symlink():
                    target.symlink_to(entry)
        abs_glob = str(NGINX.parent / "*.conf")
        rel_glob = (
            str(NGINX.parent.relative_to(main_conf.parent) / "*.conf")
            if NGINX.parent.is_relative_to(main_conf.parent)
            else None
        )
        if main_conf.is_file():
            main_text = main_conf.read_text(encoding="utf-8")
            patched = None
            if abs_glob in main_text:
                patched = main_text.replace(abs_glob, str(tmp_conf_d / "*.conf"))
            elif rel_glob and rel_glob in main_text:
                patched = main_text.replace(rel_glob, str(tmp_conf_d / "*.conf"))
            if patched is not None:
                patched = re.sub(
                    r"(?m)^\s*pid\s+[^;]+;",
                    f"pid {tmp_root / 'nginx.pid'};",
                    patched,
                )
                test_conf.write_text(patched, encoding="utf-8")
                command(["nginx", "-t", "-c", str(test_conf)])
                return
        mime_line = (
            "    include /etc/nginx/mime.types;\n"
            if Path("/etc/nginx/mime.types").is_file()
            else ""
        )
        test_conf.write_text(
            f"pid {tmp_root / 'nginx.pid'};\n"
            "events {}\n"
            "http {\n"
            f"{mime_line}"
            f"    include {candidate};\n"
            "}\n",
            encoding="utf-8",
        )
        command(["nginx", "-t", "-c", str(test_conf)])


def write_nginx(data):
    """Atomic replacement keeping the live file's owner and mode."""
    state = NGINX.stat()
    fd, tmp_name = tempfile.mkstemp(
        prefix=".goodmorning-native-switch-", suffix=".tmp", dir=NGINX.parent
    )
    temporary = Path(tmp_name)
    replaced = False
    try:
        os.fchmod(fd, state.st_mode & 0o777)
        with os.fdopen(fd, "wb") as target:
            fd = -1
            target.write(data)
            target.flush()
            os.fsync(target.fileno())
        os.chown(temporary, state.st_uid, state.st_gid)
        temporary.replace(NGINX)
        replaced = True
    finally:
        if fd >= 0:
            os.close(fd)
        if not replaced:
            temporary.unlink(missing_ok=True)


def staged_record(name):
    """The stage marker, or for a release that was live before, its deployment report."""
    if marker_path(name).is_file():
        return json.loads(marker_path(name).read_text())
    deployed = json.loads((ACCOUNTS / (name + "-deployment.json")).read_text())
    report = deployed["report"]
    return {
        "files": deployed["files"],
        "pythonTests": report.get(
            "stagedPythonTests", report.get("candidatePythonTests")
        ),
        "nodeTests": report.get("stagedNodeTests", report.get("candidateNodeTests")),
    }


def switch(name, engine=None):
    release = release_path(name)
    staged = staged_record(name)
    assert release.is_dir() and CURRENT.resolve() != release, (
        "Stage a new release first"
    )
    for path, value in staged["files"].items():
        assert digest(release / path) == value, "Staged release changed after staging"
    old = CURRENT.resolve()
    old_engine = ENGINE_CURRENT.resolve() if ENGINE_CURRENT.exists() else None
    new_engine = engine_path(engine) if engine else old_engine
    assert (
        new_engine
        and (new_engine / "lib/node_modules").is_dir()
        and (NODE_HOME / "bin/node").is_file()
    ), "Stage the engine first"
    # Older trees are named <other>-<opencode>; both forms end in the OpenCode version.
    expected_engine = new_engine.name.rpartition("-")[2]

    with read_db() as db:
        require_schema(db)
        require_paused(db)

    # An enabled login can exist before its private backend is provisioned.
    # Leave wholly unprovisioned accounts untouched; reject partial provisioning.
    registry_path = ACCOUNTS / "backends.json"
    registry_hash = digest(registry_path)
    identifiers, unprovisioned = provisioned()
    for identifier in unprovisioned:
        assert not (BASE / identifier).exists(), (
            "Review a partially provisioned private runtime"
        )
        for kind in ("vault", "account", "viewer"):
            state = subprocess.run(
                ["systemctl", "is-active", f"goodmorning-{kind}@{identifier}.service"],
                capture_output=True,
                text=True,
                timeout=10,
            ).stdout.strip()
            assert state == "inactive", "Review an unregistered account service"

    store, gateway, configs, bridges = live_clients(old, identifiers)
    ticket = {"deployment": name}

    def idle():
        check_idle(store, bridges, ticket)

    busy = wait_idle(idle, IDLE_TIMEOUT)
    if busy:
        print(json.dumps({"notIdle": busy, "changed": False}))
        sys.exit(NOT_IDLE)

    probe = """import json, sys
from pathlib import Path
from goodmorning.runtime_files import profile_fields
from goodmorning.setup_check import profile_status
from goodmorning.briefings.briefing_document import parse
root=Path(sys.argv[1])
status=profile_status(root,profile_fields(root),website_language='en')
count=0
for pattern in ('*.gm.json','*.gn.json'):
 for path in (root/'daily').glob(pattern):
  assert not path.is_symlink()
  parse(path.read_text());count+=1
print(json.dumps({'profileReady':status['profile_ready'],'nativeEditions':count}))
"""
    env = dict(os.environ, PYTHONDONTWRITEBYTECODE="1", PYTHONPATH=str(release / "src"))
    profiles = [
        json.loads(
            command(
                [PYTHON, "-B", "-c", probe, str(BASE / identifier / "secretary")],
                cwd=release,
                env=env,
            ).stdout
        )
        for identifier in identifiers
    ]

    def passwords():
        with store.db() as db:
            return [
                tuple(row)
                for row in db.execute(
                    "SELECT id,salt,digest,revision,temporary,enabled FROM users ORDER BY id"
                )
            ]

    def languages():
        with store.db() as db:
            return [
                tuple(row)
                for row in db.execute(
                    "SELECT key,value FROM metadata WHERE key LIKE 'website-%' ORDER BY key"
                )
            ]

    before, before_languages = passwords(), languages()
    protected_paths = [registry_path]
    for identifier in identifiers:
        volume = BASE / identifier
        protected_paths.extend(
            p
            for p in (volume / "secretary").rglob("*")
            if p.is_file() and not p.is_symlink()
        )
        protected_paths.append(volume / "engine.json")
    protected = {str(p): digest(p) for p in protected_paths if p.is_file()}

    def unchanged():
        return (
            passwords() == before
            and languages() == before_languages
            and all(digest(path) == value for path, value in protected.items())
            and digest(registry_path) == registry_hash
            and all(not (BASE / identifier).exists() for identifier in unprovisioned)
        )

    def wait_ready():
        deadline = time.monotonic() + 75
        while True:
            try:
                # The clients built above speak the previous release's engine protocol.
                command(
                    [PYTHON, "-B", str(HELPER), "ready", name, json.dumps(ticket)],
                    timeout=120,
                )
                for config in configs.values():
                    request = Request(
                        "http://127.0.0.1:" + str(config["viewerPort"]) + "/chat",
                        headers={
                            "Authorization": "Bearer " + config["gatewayKey"],
                            "X-GoodMorning-Origin": "https://" + HOST,
                        },
                    )
                    with urlopen(request, timeout=5) as response:
                        assert (
                            response.status == 200
                            and b"/icons/app-32.png" in response.read()
                        )
                try:
                    response = urlopen("https://" + HOST + "/login", timeout=8)
                except HTTPError as error:
                    response = error
                with response:
                    assert (
                        response.status == 503
                        and b"maintenance-status" in response.read()
                    )
                    assert response.headers.get("Retry-After") == "60"
                return
            except Exception:
                if time.monotonic() >= deadline:
                    raise
                time.sleep(1)

    candidate_nginx = (release / "deploy/nginx-goodmorning.conf").read_bytes()
    assert (
        NGINX.is_file()
        and not NGINX.is_symlink()
        and HOOK.is_file()
        and not HOOK.is_symlink()
    )
    # Validate candidate nginx config BEFORE reserving or stopping any healthy services.
    if NGINX.read_bytes() != candidate_nginx:
        validate_nginx(candidate_nginx)
    backup = ACCOUNTS / f"{name}-unit-backup-{int(time.time())}"
    backup.mkdir(mode=0o700)
    accounts = [
        f"goodmorning-account@{identifier}.service" for identifier in identifiers
    ]
    sockets = [f"goodmorning-account@{identifier}.socket" for identifier in identifiers]
    viewers = [f"goodmorning-viewer@{identifier}.service" for identifier in identifiers]
    services = sockets + viewers + ["goodmorning-gateway.service"]
    try:
        reserve(store, ticket)
    except Busy as error:
        print(json.dumps({"notIdle": str(error), "changed": False}))
        sys.exit(NOT_IDLE)
    installed, listen_backups = [], []
    switched, nginx_changed, engine_switched = False, False, False
    ticket_held = True
    started = time.monotonic()
    try:
        command(["systemctl", "stop", "goodmorning-gateway.service", *viewers])
        idle()
        assert unchanged()
        command(
            [
                "systemctl",
                "stop",
                *(
                    sockets
                    if Path("/etc/systemd/system/goodmorning-account@.socket").exists()
                    else []
                ),
                *accounts,
            ]
        )
        # Engines used to start at boot; now their sockets start them on demand.
        command(["systemctl", "disable", *accounts])
        for identifier in identifiers:
            listen = (
                Path("/etc/systemd/system")
                / f"goodmorning-account@{identifier}.socket.d"
            )
            dir_created = not listen.exists()
            listen.mkdir(mode=0o755, exist_ok=True)
            listen_file = listen / "listen.conf"
            backup_file = None
            if listen_file.exists():
                backup_file = backup / f"listen-{identifier}.conf"
                shutil.copy2(listen_file, backup_file)
            listen_backups.append((listen_file, backup_file, dir_created))
            write_text_atomic(
                listen_file,
                f"[Socket]\nListenStream=127.0.0.1:{configs[identifier]['chamberPort']}\n",
            )
        for unit in UNITS:
            if install(
                release / "deploy" / unit, Path("/etc/systemd/system") / unit, backup
            ):
                installed.append(Path("/etc/systemd/system") / unit)
        if install(release / "deploy/goodmorning-certbot-hook.py", HOOK, backup):
            installed.append(HOOK)
            HOOK.chmod(0o755)
        replace_symlink(CURRENT, release)
        switched = True
        if new_engine != old_engine:
            replace_symlink(ENGINE_CURRENT, new_engine.name)
            engine_switched = True
        command(["systemctl", "daemon-reload"])
        command(["systemctl", "enable", *MAINTENANCE_UNITS, *sockets])
        # The agents are stopped, so the engine mount is free to move.
        if (
            engine_switched
            or Path("/etc/systemd/system/goodmorning-engine.service") in installed
        ):
            command(["systemctl", "restart", "goodmorning-engine.service"])
        assert engine_version(ENGINE_MOUNT) == expected_engine, (
            "Agents must use the new engine"
        )
        if NGINX.read_bytes() != candidate_nginx:
            shutil.copy2(NGINX, backup / "nginx-goodmorning.conf")
            write_nginx(candidate_nginx)
            nginx_changed = True
            command(["nginx", "-t"])
            command(["systemctl", "reload", "nginx"])
        command(["systemctl", "start", *services])
        wait_ready()
        assert unchanged(), "Protected records, passwords or preferences changed"
        for unit in services:
            command(["systemctl", "is-active", "--quiet", unit])
        for identifier in identifiers:
            pid = command(
                [
                    "systemctl",
                    "show",
                    "--property=MainPID",
                    "--value",
                    f"goodmorning-account@{identifier}.service",
                ]
            ).stdout.strip()
            assert (Path("/proc") / pid / "cwd").resolve() == release, (
                "Agent must use the new release directory"
            )
        gateway.clear_ticket(ticket)
        ticket_held = False
        assert not gateway.ticket()
        with store.db() as db:
            require_paused(db)
    except BaseException:
        best_effort(
            ["systemctl", "stop", "goodmorning-gateway.service", *viewers, *accounts]
        )
        best_effort(["systemctl", "disable", "--now", *sockets], timeout=60)
        if switched:
            try:
                replace_symlink(CURRENT, old)
            except OSError as error:
                print(f"rollback CURRENT symlink failed: {error}", file=sys.stderr)
        if engine_switched:
            try:
                if old_engine:
                    replace_symlink(ENGINE_CURRENT, old_engine.name)
                else:
                    ENGINE_CURRENT.unlink(missing_ok=True)
            except OSError as error:
                print(f"rollback ENGINE_CURRENT failed: {error}", file=sys.stderr)
        for listen_file, backup_file, dir_created in reversed(listen_backups):
            try:
                if backup_file is not None and backup_file.exists():
                    shutil.copy2(backup_file, listen_file)
                else:
                    listen_file.unlink(missing_ok=True)
                    if dir_created:
                        try:
                            listen_file.parent.rmdir()
                        except OSError:
                            pass
            except OSError as error:
                print(
                    f"rollback listen.conf failed ({listen_file}): {error}",
                    file=sys.stderr,
                )
        for target in installed:
            try:
                if (backup / target.name).exists():
                    shutil.copy2(backup / target.name, target)
                else:
                    best_effort(
                        ["systemctl", "disable", "--now", target.name], timeout=30
                    )
                    target.unlink(missing_ok=True)
            except OSError as error:
                print(f"rollback unit failed ({target}): {error}", file=sys.stderr)
        if nginx_changed:
            try:
                write_nginx((backup / "nginx-goodmorning.conf").read_bytes())
            except OSError as error:
                print(f"rollback nginx file failed: {error}", file=sys.stderr)
            best_effort(["nginx", "-t"])
            best_effort(["systemctl", "reload", "nginx"])
        best_effort(["systemctl", "daemon-reload"])
        if (
            engine_switched
            or Path("/etc/systemd/system/goodmorning-engine.service") in installed
        ):
            best_effort(["systemctl", "restart", "goodmorning-engine.service"])
        if Path("/etc/systemd/system/goodmorning-account@.socket").exists():
            best_effort(["systemctl", "enable", *sockets])
            best_effort(["systemctl", "start", *services])
        else:
            # The restored units start engines at boot again.
            best_effort(["systemctl", "enable", *accounts])
            best_effort(
                [
                    "systemctl",
                    "start",
                    *accounts,
                    *viewers,
                    "goodmorning-gateway.service",
                ]
            )
        raise
    finally:
        if ticket_held:
            try:
                gateway.clear_ticket(ticket)
            except Exception as error:
                print(f"rollback clear_ticket failed: {error}", file=sys.stderr)
    # Only after the switch, so a rollback keeps the previous release's timer.
    obsolete = [Path("/etc/systemd/system") / unit for unit in OBSOLETE_UNITS]
    if any(path.exists() for path in obsolete):
        if obsolete[0].exists():
            command(["systemctl", "disable", "--now", obsolete[0].name])
        for path in obsolete:
            path.unlink(missing_ok=True)
        command(["systemctl", "daemon-reload"])
    report = {
        "release": str(release),
        "previousReleasePreserved": str(old),
        "verifiedPublicFiles": len(staged["files"]),
        "stagedPythonTests": staged["pythonTests"],
        "stagedNodeTests": staged["nodeTests"],
        "protectedPrivateFiles": len(protected),
        "recordsPasswordsAndPreferencesUnchanged": True,
        "idleAccountsRestarted": len(accounts),
        "unprovisionedAccountsUntouched": len(unprovisioned),
        "engine": new_engine.name,
        "previousEngine": old_engine.name if old_engine else None,
        "vaultsNotRestarted": True,
        "modelCalls": 0,
        "profiles": profiles,
        "updatedFiles": [str(path) for path in installed]
        + ([str(NGINX)] if nginx_changed else []),
        "switchSeconds": round(time.monotonic() - started),
    }
    path = ACCOUNTS / (name + "-deployment.json")
    path.write_text(
        json.dumps(
            {"report": report, "files": staged["files"], "protectedHashes": protected},
            indent=2,
        )
    )
    path.chmod(0o600)
    print(json.dumps(report))


def ready(name, ticket):
    """Probe every engine and check idle in a fresh process, so the clients come from release NAME's code."""
    identifiers, _ = provisioned()
    store, _, _, bridges = live_clients(release_path(name), identifiers)
    for bridge in bridges.values():
        bridge.request("/api/session/active")
    check_idle(store, bridges, json.loads(ticket))


def main(argv):
    assert os.geteuid() == 0, "Run as root"
    sys.dont_write_bytecode = True
    if argv[:1] == ["stage"] and len(argv) == 3:
        stage(Path(argv[1]), argv[2])
    elif argv[:1] == ["engine"] and len(argv) == 2:
        stage_engine(argv[1])
    elif argv[:1] == ["ready"] and len(argv) == 3:
        ready(*argv[1:])
    elif argv[:1] == ["switch"] and len(argv) in (2, 3):
        try:
            switch(*argv[1:])
        except Exception:
            # The caller's session may not survive to read stderr; keep the cause privately.
            error = ACCOUNTS / f"{argv[1]}-switch-error.txt"
            error.write_text(traceback.format_exc())
            error.chmod(0o600)
            raise
    else:
        raise SystemExit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
