"""The newest Android app release, read from this repository's GitHub releases and cached.

The app and the website inside it ask their own GoodMorning server, so a phone needs no access to
GitHub's API to learn about updates. Installed apps download the APK from the release; people
installing it, as in mainland China where GitHub is often unreachable, get the server's own copy.
"""

import hashlib
import json
import re
import threading
import time
from urllib.request import Request, build_opener

RELEASES = "https://api.github.com/repos/S-Sebb/GoodMorning/releases?per_page=10"
FRESH_SECONDS = 600
APK_LIMIT = 64 << 20
_cache = {"at": 0.0, "release": {}}
_lock = threading.Lock()
_apk = {"name": "", "code": 0, "data": b"", "etag": ""}
_apk_lock = threading.Lock()


def newest(releases):
    """The highest published android-v<code> release with an APK, pre-releases included while the app is in beta."""
    best = {}
    for release in releases if isinstance(releases, list) else []:
        tag = re.fullmatch(r"android-v(\d{1,6})", str(release.get("tag_name", "")))
        if not tag or release.get("draft") or int(tag[1]) <= best.get("code", 0):
            continue
        apk = next(
            (
                asset["browser_download_url"]
                for asset in release.get("assets", [])
                if str(asset.get("browser_download_url", "")).startswith(
                    "https://github.com/"
                )
                and asset["browser_download_url"].endswith(".apk")
            ),
            None,
        )
        if apk:
            best = {
                "code": int(tag[1]),
                "name": str(release.get("name") or tag[0])[:40],
                "apk": apk,
            }
    return best


def fetch():
    """Separate so tests can replace the network."""
    request = Request(
        RELEASES,
        headers={"Accept": "application/vnd.github+json", "User-Agent": "GoodMorning"},
    )
    with build_opener().open(request, timeout=10) as response:
        return json.loads(response.read(1 << 20))


def latest():
    """The cached newest release, refreshed every ten minutes; the last answer stays while GitHub is unreachable."""
    with _lock:
        if time.time() - _cache["at"] >= FRESH_SECONDS:
            _cache["at"] = time.time()
            try:
                _cache["release"] = newest(fetch())
            except (OSError, ValueError):
                pass
        return _cache["release"]


def download(url):
    """Separate so tests can replace the network."""
    with build_opener().open(
        Request(url, headers={"User-Agent": "GoodMorning"}), timeout=90
    ) as response:
        data = response.read(APK_LIMIT + 1)
    if len(data) > APK_LIMIT or not data.startswith(b"PK"):
        raise ValueError("Not an APK")
    return data


def apk():
    """(release name, bytes) of the newest APK, fetched once per build; the last copy stays while GitHub fails."""
    release = latest()
    with _apk_lock:
        if release and release["code"] != _apk["code"]:
            try:
                data = download(release["apk"])
                _apk.update(
                    name=release["name"],
                    code=release["code"],
                    data=data,
                    etag='"apk-' + hashlib.sha256(data).hexdigest()[:16] + '"',
                )
            except (OSError, ValueError):
                pass
        return (_apk["name"], _apk["data"]) if _apk["data"] else None


def apk_meta(name, data):
    """Returns (etag, version_code_or_none) for an APK returned by apk(), avoiding repeat hashes."""
    with _apk_lock:
        if _apk["name"] == name and _apk["data"] is data and _apk.get("etag"):
            return _apk["etag"], (_apk["code"] or None)
    return '"apk-' + hashlib.sha256(data).hexdigest()[:16] + '"', None
