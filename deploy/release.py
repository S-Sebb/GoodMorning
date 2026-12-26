"""Deploy origin/main to the live website in one guarded run.

Run from the primary checkout on an up-to-date main:
    uv run --no-project python deploy/release.py

Order: preflight, public archive, stage and test on the server while live,
stage the OpenCode engine pinned in deploy/engine.json while live, pause, switch (waits
for idle), paused checks, resume, public login check, tag.
The website is paused only for the switch and the paused checks.

With --already-paused (the owner paused the site for an incident) it deploys into that
pause, skips pausing, resuming and the public login check, and leaves the site paused.
"""

import argparse
import gzip
import hashlib
import importlib.util
import io
import json
import subprocess
import sys
import tarfile
import tempfile
import time
from datetime import date
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[1]
SERVER = "SebOracle"
SERVER_PYTHON = "sudo -n /opt/goodmorning/python/bin/python -B"
ADMIN = (
    SERVER_PYTHON
    + " /opt/goodmorning/current/scripts/goodmorning.py admin --account-mount /srv/goodmorning/live/accounts"
)
# Keep Pillow/cryptography pins in sync with .github/workflows/validate.yml and tests/benchmarks/trial.py.
UV_BROWSER = [
    "uv",
    "run",
    "--no-project",
    "--with",
    "Pillow>=10,<13",
    "--with",
    "cryptography>=44",
    "--with",
    "playwright",
    "python",
]

spec = importlib.util.spec_from_file_location(
    "deploy_native", ROOT / "deploy/deploy_native.py"
)
helper = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helper)


class Stop(Exception):
    """A gate failed; the message says what state the website is in."""


def run(*args, **kwargs):
    return subprocess.run(
        args, cwd=ROOT, check=True, text=True, capture_output=True, **kwargs
    ).stdout.strip()


def ssh(script, timeout=120):
    return subprocess.run(
        ["ssh", "-o", "BatchMode=yes", SERVER, script],
        text=True,
        capture_output=True,
        timeout=timeout,
    )


def server(script, timeout=120):
    result = ssh(script, timeout)
    if result.returncode:
        raise Stop(
            f"Server command failed ({result.returncode}): {(result.stderr or result.stdout)[-3000:]}"
        )
    return result.stdout.strip()


def build_archive(commit, target, *, rune_app_dir=None):
    """The public archive: allowlisted regular files from the commit plus optional staged Rune web bundle.

    Byte-for-byte reproducible, so an interrupted deployment can rerun under the same name.
    """
    raw = subprocess.run(
        ["git", "archive", "--format=tar", commit],
        cwd=ROOT,
        check=True,
        capture_output=True,
    ).stdout
    staged_entries = []
    if rune_app_dir is not None:
        dist = Path(rune_app_dir)
        if (
            not (dist / "index.html").is_file()
            or not (dist / "manifest.json").is_file()
        ):
            raise Stop(
                f"Rune web bundle at {dist} is missing index.html or manifest.json."
            )
        for path in sorted(dist.rglob("*")):
            if path.is_symlink() or not path.is_file():
                continue
            rel = path.relative_to(dist).as_posix()
            info = tarfile.TarInfo(f"rust/web-dist/app/{rel}")
            data = path.read_bytes()
            info.size = len(data)
            info.mtime = 0
            info.mode = 0o644
            info.uid = 0
            info.gid = 0
            info.uname = ""
            info.gname = ""
            staged_entries.append((info, data))
    with (
        tarfile.open(fileobj=io.BytesIO(raw)) as archive,
        open(target, "wb") as file,
        gzip.GzipFile(filename="", mode="wb", fileobj=file, mtime=0) as compressed,
        tarfile.open(fileobj=compressed, mode="w") as public,
    ):
        members = [
            item
            for item in archive.getmembers()
            if item.isfile()
            and Path(item.name).parts[0] in helper.ALLOWED
            and not helper.is_excluded(Path(item.name))
        ]
        all_members = members + [info for info, _ in staged_entries]
        helper.check_members(all_members)
        for item in members:
            public.addfile(item, archive.extractfile(item))
        for info, data in staged_entries:
            public.addfile(info, io.BytesIO(data))
    return len(all_members)


def fetch(path):
    try:
        response = urlopen("https://" + helper.HOST + path, timeout=15)
    except HTTPError as error:
        response = error
    with response:
        return response.status, response.headers, response.read()


def paused_checks(version):
    status, headers, body = fetch("/")
    assert (
        status == 503
        and headers.get("Retry-After") == "60"
        and headers.get("Cache-Control") == "no-store"
    ), "Maintenance response"
    for text in (
        "maintenance-status",
        "/maintenance.css",
        "Please come back later",
        "请稍后再来",
    ):
        assert text.encode() in body, "Maintenance page lacks " + text
    for asset in ("/maintenance.css", "/desk-secretary.png", "/icons/app-32.png"):
        assert fetch(asset)[0] == 200, asset + " does not load"
    release = json.loads(fetch("/api/release")[2])["release"]
    assert release == version, f"Live release reports {release}, expected {version}"


def preflight(already_paused):
    if run("git", "branch", "--show-current") != "main" or run(
        "git", "status", "--porcelain"
    ):
        raise Stop("Use a clean primary checkout on main.")
    run("git", "fetch", "--quiet", "origin")
    commit = run("git", "rev-parse", "HEAD")
    if commit != run("git", "rev-parse", "origin/main"):
        raise Stop("Run git pull --ff-only first: HEAD is not origin/main.")
    checks = json.loads(
        run("gh", "api", f"repos/{{owner}}/{{repo}}/commits/{commit}/check-runs")
    )["check_runs"]
    if not any(
        check["name"] == "contracts" and check["conclusion"] == "success"
        for check in checks
    ):
        raise Stop("CI has not passed on this commit yet.")
    sys.path.insert(0, str(ROOT / "src"))
    from goodmorning.web.release import patch_notes

    notes = patch_notes()
    if not notes:
        raise Stop("Patch notes are invalid.")
    live = "Website is live" in server(ADMIN + " pause-status")
    if already_paused and live:
        raise Stop("The website is live; deploy without --already-paused.")
    if not already_paused and not live:
        raise Stop(
            "The website is already paused: another deployment or incident is in progress. Ask the owner."
        )
    return commit, notes[0]["version"]


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        "--skip-browser",
        action="store_true",
        help="skip the public Chromium login check",
    )
    parser.add_argument(
        "--already-paused",
        action="store_true",
        help="deploy into a pause the owner set for an incident, and leave the site paused",
    )
    parser.add_argument(
        "--rune-app-dir",
        type=Path,
        default=None,
        help="path to a pre-built Rune web bundle directory (default: build via rust/scripts/build_web_app.py)",
    )
    parser.add_argument(
        "--skip-rune-web",
        action="store_true",
        help="omit the Rune Web WASM bundle from the release archive (serves legacy HTML)",
    )
    args = parser.parse_args()
    started = time.monotonic()
    commit, version = preflight(args.already_paused)
    name = f"{date.today():%Y%m%d}-ship-{commit[:7]}"
    stage_dir = f"/tmp/opencode/{name}"
    print(f"Deploying {version} as {name}", flush=True)

    with tempfile.TemporaryDirectory() as directory:
        rune_dist = None
        if not args.skip_rune_web:
            if args.rune_app_dir is not None:
                rune_dist = args.rune_app_dir
            elif (ROOT / "rust/web-dist/app/manifest.json").is_file():
                rune_dist = ROOT / "rust/web-dist/app"
            elif (ROOT / "rust/scripts/build_web_app.py").is_file():
                rune_dist = Path(directory) / "rune-app"
                print("Building Rune Web WASM bundle for release...", flush=True)
                run(
                    "uv",
                    "run",
                    "--no-project",
                    "--with",
                    "brotli",
                    "--with",
                    "Pillow>=10,<13",
                    "python",
                    str(ROOT / "rust/scripts/build_web_app.py"),
                    "--out",
                    str(rune_dist),
                )
        archive = Path(directory) / f"{name}.tar.gz"
        files = build_archive(commit, archive, rune_app_dir=rune_dist)
        server(f"install -d -m 700 {stage_dir}")
        run(
            "scp",
            "-q",
            str(archive),
            str(ROOT / "deploy/deploy_native.py"),
            f"{SERVER}:{stage_dir}/",
        )
        archive_hash = hashlib.sha256(archive.read_bytes()).hexdigest()
    if archive_hash not in server(f"sha256sum {stage_dir}/{name}.tar.gz"):
        raise Stop("Uploaded archive differs from the local build.")
    helper_command = f"{SERVER_PYTHON} {stage_dir}/deploy_native.py"
    print("Staging and testing on the server; the website stays live...", flush=True)
    staged = json.loads(
        server(
            f"{helper_command} stage {stage_dir}/{name}.tar.gz {name}", timeout=1500
        ).splitlines()[-1]
    )
    # Only the version that passed trials ships; bump deploy/engine.json in a reviewed change.
    opencode = json.loads((ROOT / "deploy/engine.json").read_text())["opencode"]
    print(f"Staging OpenCode {opencode}; the website stays live...", flush=True)
    engine = json.loads(
        server(f"{helper_command} engine {opencode}", timeout=1200).splitlines()[-1]
    )["engine"]

    if not args.already_paused:
        server(f'{ADMIN} pause --reason "deploy {name}" --by "GoodMorning agent"')
    paused = time.monotonic()
    print("Website paused; switching once idle...", flush=True)
    result = ssh(
        f"{helper_command} switch {name} {engine}", timeout=helper.IDLE_TIMEOUT + 600
    )
    if result.returncode == helper.NOT_IDLE:
        if args.already_paused:
            raise Stop(
                "Work did not finish within the idle timeout. Nothing changed; the website stays paused."
            )
        server(ADMIN + " resume")
        raise Stop(
            "Work did not finish within the idle timeout. Nothing changed; the website was resumed."
        )
    if result.returncode:
        raise Stop(
            "Switch failed and the helper restored the previous release. The website is still paused; "
            "inspect before resuming:\n" + (result.stderr or result.stdout)[-3000:]
        )
    report = json.loads(result.stdout.splitlines()[-1])
    try:
        paused_checks(version)
    except (AssertionError, OSError, ValueError) as error:
        raise Stop(
            f"Paused check failed: {error}. The new release is live but the website stays paused; "
            "inspect, then resume or roll back."
        ) from error
    if not args.already_paused:
        server(ADMIN + " resume")
        if "Website is live" not in server(ADMIN + " pause-status"):
            raise Stop("Resume was not confirmed.")
    downtime = time.monotonic() - paused

    if not args.skip_browser and not args.already_paused:
        with tempfile.TemporaryDirectory() as artifacts:
            login = subprocess.run(
                [*UV_BROWSER, "tests/browser/login.py", "--artifacts", artifacts],
                cwd=ROOT,
                text=True,
                capture_output=True,
                timeout=900,
            )
        if login.returncode:
            server(
                f'{ADMIN} pause --reason "public check failed after {name}" --by "GoodMorning agent"'
            )
            raise Stop(
                "Public login check failed; the website is paused again. Inspect:\n"
                + login.stdout[-2000:]
                + login.stderr[-2000:]
            )

    run("git", "tag", f"deploy/{name}", commit)
    run("git", "push", "--quiet", "origin", f"deploy/{name}")
    print(
        json.dumps(
            {
                "release": name,
                "version": version,
                "publicFiles": files,
                "archiveSha256": archive_hash,
                "stagedTests": {
                    "python": staged["pythonTests"],
                    "node": staged["nodeTests"],
                },
                "switch": {
                    key: report[key]
                    for key in (
                        "protectedPrivateFiles",
                        "idleAccountsRestarted",
                        "engine",
                        "previousEngine",
                        "updatedFiles",
                        "switchSeconds",
                    )
                },
                "publicLoginCheck": not (args.skip_browser or args.already_paused),
                "resumed": not args.already_paused,
                "pausedSeconds": round(downtime),
                "totalSeconds": round(time.monotonic() - started),
            },
            ensure_ascii=False,
        )
    )


if __name__ == "__main__":
    try:
        main()
    except Stop as error:
        sys.exit(f"Stopped: {error}")
