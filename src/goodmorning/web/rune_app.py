"""Serving helpers for GoodMorning's Rune Web WASM shell (`gm_web`).

Whenever staged `gm_web` artifacts exist on disk (`dist_available()`), Rune WASM is the
default web UI for all page routes (`/`, `/gm`, `/gn`, `/d/...`, `/schedule`, `/chat`,
`/letters`, `/about-me`, `/initialize`) unless `GM_UI=legacy` (or `html`) or `?ui=legacy`
(or `?ui=html`) is explicitly requested. `/offline/gm` and `/offline/gn` remain self-contained
offline HTML by default unless `?ui=rune` is explicitly requested, and bare checkouts without
staged WASM fall back gracefully to legacy HTML. Static bundle files under `/rune-app/` are
validated strictly against traversal, served directly from disk (including in the hosted
gateway so large `.wasm` modules bypass the 4 MB backend proxy cap), and prefer build-time
precompressed `.br` / `.gz` sidecars for zero on-the-fly compression latency.
"""

from __future__ import annotations

import hashlib
import html
import json
import os
import re
import stat as stat_mod
import threading
from collections import OrderedDict
from datetime import datetime
from http.cookies import CookieError, SimpleCookie
from pathlib import Path
from urllib.parse import parse_qs

from goodmorning.briefings.briefing_web import ASSETS
from goodmorning.web.briefing_resources import ByteCache
from goodmorning.web.chat_theme import clock_theme

RUNE_APP_ROUTE = re.compile(
    r"/rune-app/("
    r"(?:[0-9a-f]{16}/)?(?:snippets/(?:[A-Za-z0-9_-]+/)+)?[A-Za-z0-9_.-]+\.(?:wasm|js|css|json|ttf)"
    r"|[0-9a-f]{16}/media/[A-Za-z0-9_.-]+\.png"
    r"|[0-9a-f]{16}/fonts/[A-Za-z0-9_.-]+\.woff2"
    r"|shared/[0-9a-f]{16}/(?:[A-Za-z0-9_-]+/)*[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*\.(?:woff2|png|svg|webp|ttf|css|js|wasm|json)"
    r")"
)
# Only files nested inside a content-hashed 16-hex `<bundle_hash>/` or `shared/<sha16>/`
# directory receive 1-year `immutable` caching; unhashed top-level paths always stay `no-cache`.
IMMUTABLE_BUNDLE_RE = re.compile(r"^(?:[0-9a-f]{16}|shared/[0-9a-f]{16})/")
SHARED_ASSET_REL_RE = re.compile(
    r"^shared/[0-9a-f]{16}/(?:[A-Za-z0-9_-]+/)*[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*\.(?:woff2|png|svg|webp|ttf|css|js|wasm|json)$"
)
BUNDLE_HASH_RE = re.compile(r"^[0-9a-f]{16}$")
STAGED_MEDIA_REL_RE = re.compile(
    r"^(?:[0-9a-f]{16}|shared/[0-9a-f]{16})/media/[A-Za-z0-9_.-]+\.png$"
)
STAGED_FONT_REL_RE = re.compile(
    r"^(?:[0-9a-f]{16}|shared/[0-9a-f]{16})/fonts/[A-Za-z0-9_.-]+\.woff2$"
)
RUNE_PAGE_ROUTES = re.compile(
    r"^(?:/|/index\.html|/(?:offline/)?(?:gm|gn)|/schedule|/chat|/letters(?:/\d{4}-\d{2}-\d{2})?|/about-me|/initialize|/d/\d{4}-\d{2}-\d{2}/(?:gm|gn))$"
)

# Internal backend->gateway marker header identifying a Rune WASM shell response so the gateway
# never sniffs HTML response bodies; always stripped before writing client headers.
RUNE_SHELL_HEADER = "X-GoodMorning-Rune-Shell"
# Sticky UI preference cookie and internal gateway->backend forwarded header.
UI_COOKIE_NAME = "GoodMorningUI"
UI_PREF_HEADER = "X-GoodMorning-UI"

# Strict CSP for the Rune WASM shell: zero `'unsafe-inline'` scripts, permits `'wasm-unsafe-eval'`
# for WebAssembly instantiation and `style-src 'self' 'unsafe-inline'` for Rune's accessibility
# mirror and hidden text-input proxy positioning.
RUNE_SHELL_CSP = (
    "default-src 'none'; "
    "style-src 'self' 'unsafe-inline'; "
    "script-src 'self' 'wasm-unsafe-eval'; "
    "img-src 'self' blob: data:; "
    "font-src 'self'; "
    "connect-src 'self'; "
    "manifest-src 'self'; "
    "worker-src 'self'; "
    "base-uri 'none'; "
    "frame-ancestors 'none'; "
    "form-action 'self'"
)

_MIME_BY_SUFFIX = {
    ".wasm": "application/wasm",
    ".js": "text/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8",
    ".json": "application/json",
    ".png": "image/png",
    ".svg": "image/svg+xml",
    ".ttf": "font/ttf",
    ".webp": "image/webp",
    ".woff2": "font/woff2",
}

_WEB_ASSET_SUFFIXES = (".woff2", ".svg", ".webp", ".png")
_MANIFEST_CACHE: tuple[tuple[str, int, int, int, int], dict[str, object]] | None = None

# Bounded thread-safe caches keyed by `(resolved_path, st_ino, st_mtime_ns, st_ctime_ns, st_size, encoding)`.
# Hot precompressed assets (e.g. ~4-6 MB `.wasm.br`, JS/CSS sidecars) share a single immutable
# `bytes` object across concurrent requests instead of allocating a fresh copy and re-hashing
# SHA-256 on every request.
_MAX_ASSET_CACHE_BYTES = 32 * 1024 * 1024
_MAX_ASSET_ENTRY_BYTES = 12 * 1024 * 1024
_MAX_ASSET_CACHE_ENTRIES = 64
_MAX_ETAG_CACHE_ENTRIES = 128


class _InflightLoad:
    __slots__ = ("event", "result", "waiters")

    def __init__(self) -> None:
        self.event = threading.Event()
        self.result: tuple[bytes, str] | None = None
        self.waiters = 0


_STATIC_CACHE_LOCK = threading.Lock()
_STATIC_ASSET_CACHE = ByteCache(_MAX_ASSET_CACHE_BYTES, _MAX_ASSET_CACHE_ENTRIES)
_STATIC_ETAG_CACHE: OrderedDict[tuple[str, int, int, int, int, str | None], str] = (
    OrderedDict()
)
_STATIC_INFLIGHT: dict[tuple[str, int, int, int, int, str | None], _InflightLoad] = {}


def clear_static_asset_cache() -> None:
    """Clears cached Rune static asset bytes, ETags, and parsed manifest metadata."""
    global _MANIFEST_CACHE
    with _STATIC_CACHE_LOCK:
        _STATIC_ASSET_CACHE.items.clear()
        _STATIC_ASSET_CACHE.size = 0
        _STATIC_ETAG_CACHE.clear()
        _MANIFEST_CACHE = None


def dist_dir() -> Path:
    """Returns the configured directory containing staged `gm_web` WASM artifacts."""
    override = os.environ.get("GM_RUNE_APP_DIR", "").strip()
    if override:
        return Path(override).expanduser().resolve()
    # ASSETS is `<repo>/assets/web` -> parents[1] is `<repo>`.
    return (ASSETS.parents[1] / "rust" / "web-dist" / "app").resolve()


def dist_available() -> bool:
    """True when staged `gm_web` artifacts (`index.html` + `manifest.json`) exist safely on disk."""
    root = dist_dir()
    index = root / "index.html"
    manifest = root / "manifest.json"
    return (
        root.is_dir()
        and not root.is_symlink()
        and index.is_file()
        and not index.is_symlink()
        and manifest.is_file()
        and not manifest.is_symlink()
    )


def normalize_ui_mode(value: str | None) -> str | None:
    """Normalizes a UI preference token to `'legacy'`, `'rune'`, or `None`."""
    if not value:
        return None
    token = value.strip().lower()
    if token in ("legacy", "html"):
        return "legacy"
    if token == "rune":
        return "rune"
    return None


def parse_ui_query(query_string: str) -> str | None:
    """Extracts an explicit `?ui=legacy|html|rune` preference from a query string."""
    if not query_string:
        return None
    explicit = parse_qs(query_string, keep_blank_values=True).get("ui")
    if not explicit:
        return None
    return normalize_ui_mode(explicit[0])


def parse_ui_cookie(cookie_header: str) -> str | None:
    """Reads and validates the sticky `GoodMorningUI` preference cookie."""
    if not cookie_header or UI_COOKIE_NAME not in cookie_header:
        return None
    jar = SimpleCookie()
    try:
        jar.load(cookie_header[:4096])
    except (ValueError, CookieError):
        return None
    morsel = jar.get(UI_COOKIE_NAME)
    return normalize_ui_mode(morsel.value) if morsel is not None else None


def ui_cookie_header(choice: str, *, secure: bool = False) -> str:
    """Builds a `Set-Cookie` header value persisting `legacy` or clearing on `rune`."""
    secure_attr = "; Secure" if secure else ""
    if normalize_ui_mode(choice) == "legacy":
        return (
            f"{UI_COOKIE_NAME}=legacy; Path=/{secure_attr}; "
            "HttpOnly; SameSite=Lax; Max-Age=31536000"
        )
    return f"{UI_COOKIE_NAME}=; Path=/{secure_attr}; HttpOnly; SameSite=Lax; Max-Age=0"


def wants_rune_ui(
    path: str,
    query_string: str = "",
    *,
    is_offline: bool = False,
    cookie_value: str | None = None,
) -> bool:
    """True when the request should render the Rune Web WASM shell instead of legacy HTML.

    Strict precedence order:
    1. Explicit query `?ui=legacy|html|rune`
    2. Offline safety invariant (`/offline/gm`, `/offline/gn` stay HTML unless `?ui=rune`)
    3. `GM_UI` environment override (`legacy`/`html`/`rune`)
    4. Sticky `GoodMorningUI` cookie (`legacy`/`rune`)
    5. Default (`True` whenever `dist_available()` is `True`)
    """
    if not RUNE_PAGE_ROUTES.fullmatch(path):
        return False
    offline = is_offline or path.startswith("/offline/")
    explicit = parse_ui_query(query_string)
    if explicit == "legacy":
        return False
    if explicit == "rune":
        return dist_available()
    if offline:
        return False
    env_mode = normalize_ui_mode(os.environ.get("GM_UI", ""))
    if env_mode == "legacy":
        return False
    if env_mode == "rune":
        return dist_available()
    cookie_mode = normalize_ui_mode(cookie_value)
    if cookie_mode == "legacy":
        return False
    if cookie_mode == "rune":
        return dist_available()
    return dist_available()


def _parse_accept_encoding(header: str) -> dict[str, float]:
    """Parses an RFC 9110 Accept-Encoding header into lowercase encoding -> q-value."""
    if not header:
        return {}
    encodings: dict[str, float] = {}
    for part in header.lower().split(","):
        token, *params = part.strip().split(";")
        token = token.strip()
        if not token:
            continue
        q = 1.0
        try:
            for param in params:
                p = param.strip()
                if p.startswith("q="):
                    q = float(p[2:])
            encodings[token] = q if 0.0 <= q <= 1.0 else 0.0
        except ValueError:
            encodings[token] = 0.0
    return encodings


def preferred_encodings(
    header: str, supported: tuple[str, ...] = ("br", "gzip")
) -> list[str]:
    """Returns acceptable encodings ordered by descending q-value (q=0 excluded; ties keep `supported` order)."""
    encodings = _parse_accept_encoding(header)
    if not encodings:
        return []
    wildcard = encodings.get("*", 0.0)
    ranked: list[tuple[float, int, str]] = []
    for index, enc in enumerate(supported):
        q = encodings[enc] if enc in encodings else wildcard
        if q > 0.0:
            ranked.append((-q, index, enc))
    ranked.sort()
    return [enc for _, _, enc in ranked]


def accepts_encoding(header: str, name: str) -> bool:
    """RFC 9110 Accept-Encoding check for a specific encoding (`br`, `gzip`) with q-value support."""
    encodings = _parse_accept_encoding(header)
    if not encodings:
        return False
    if name in encodings:
        return encodings[name] > 0.0
    return encodings.get("*", 0.0) > 0.0


def _read_manifest_data(root: Path) -> dict[str, object]:
    """Reads and validates `manifest.json` metadata with stat-based cache invalidation."""
    global _MANIFEST_CACHE
    manifest = root / "manifest.json"
    empty: dict[str, object] = {
        "bundle_hash": "",
        "media": {},
        "fonts": {},
        "shared": {},
        "precache_bundle": [],
        "wasm_bytes": 0,
    }
    if manifest.is_symlink() or not manifest.is_file():
        return empty
    try:
        st = manifest.stat()
    except OSError:
        return empty
    sig = (str(manifest), st.st_ino, st.st_mtime_ns, st.st_ctime_ns, st.st_size)
    with _STATIC_CACHE_LOCK:
        if _MANIFEST_CACHE is not None and _MANIFEST_CACHE[0] == sig:
            cached = _MANIFEST_CACHE[1]
            return {
                "bundle_hash": cached["bundle_hash"],
                "media": dict(cached["media"]),
                "fonts": dict(cached["fonts"]),
                "shared": dict(cached["shared"]),
                "precache_bundle": list(cached["precache_bundle"]),
                "wasm_bytes": cached["wasm_bytes"],
            }
    try:
        payload = json.loads(manifest.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        payload = {}
    if not isinstance(payload, dict):
        payload = {}

    raw_hash = payload.get("bundle_hash")
    bundle_hash = (
        raw_hash
        if isinstance(raw_hash, str) and BUNDLE_HASH_RE.fullmatch(raw_hash)
        else ""
    )

    media_urls: dict[str, str] = {}
    raw_media = payload.get("media")
    if isinstance(raw_media, dict):
        for name, rel in raw_media.items():
            if (
                isinstance(name, str)
                and isinstance(rel, str)
                and STAGED_MEDIA_REL_RE.fullmatch(rel)
                and _safe_resolved_file(root, root / rel) is not None
            ):
                media_urls[name] = f"/rune-app/{rel}"

    font_urls: dict[str, str] = {}
    raw_fonts = payload.get("fonts")
    if isinstance(raw_fonts, dict):
        for name, rel in raw_fonts.items():
            if (
                isinstance(name, str)
                and isinstance(rel, str)
                and STAGED_FONT_REL_RE.fullmatch(rel)
                and _safe_resolved_file(root, root / rel) is not None
            ):
                font_urls[name] = f"/rune-app/{rel}"

    shared_urls: dict[str, str] = {}
    raw_shared = payload.get("shared")
    if isinstance(raw_shared, dict):
        for name, rel in raw_shared.items():
            if (
                isinstance(name, str)
                and isinstance(rel, str)
                and SHARED_ASSET_REL_RE.fullmatch(rel)
                and _safe_resolved_file(root, root / rel) is not None
            ):
                shared_urls[name] = f"/rune-app/{rel}"

    # Collect validated versioned bundle URLs for Visit #1 SW warming (`gm-precache-urls`).
    precache_bundle: list[str] = []
    seen_precache: set[str] = set()

    def _add_bundle_rel(rel: object) -> None:
        if not isinstance(rel, str) or not IMMUTABLE_BUNDLE_RE.match(rel):
            return
        url = f"/rune-app/{rel}"
        if (
            url in seen_precache
            or not RUNE_APP_ROUTE.fullmatch(url)
            or _safe_resolved_file(root, root / rel) is None
        ):
            return
        seen_precache.add(url)
        precache_bundle.append(url)

    raw_assets = payload.get("assets")
    if isinstance(raw_assets, dict):
        for name in (
            "gm_web_bg.wasm",
            "gm_web.js",
            "gm_web_bridge.js",
            "gm_web_shell.css",
            "Inter-Regular.ttf",
            "Inter-Medium.ttf",
            "Inter-SemiBold.ttf",
        ):
            if name in raw_assets:
                _add_bundle_rel(raw_assets[name])
        for name in sorted(raw_assets):
            _add_bundle_rel(raw_assets[name])
    elif bundle_hash:
        for name in (
            "gm_web_bg.wasm",
            "gm_web.js",
            "gm_web_bridge.js",
            "gm_web_shell.css",
            "Inter-Regular.ttf",
            "Inter-Medium.ttf",
            "Inter-SemiBold.ttf",
        ):
            _add_bundle_rel(f"{bundle_hash}/{name}")

    raw_snippets = payload.get("snippets")
    if isinstance(raw_snippets, list):
        for rel in raw_snippets:
            _add_bundle_rel(rel)
    elif bundle_hash:
        snippets_dir = root / bundle_hash / "snippets"
        if snippets_dir.is_dir() and not snippets_dir.is_symlink():
            for path in sorted(snippets_dir.rglob("*.js")):
                if path.is_file() and not path.is_symlink():
                    _add_bundle_rel(path.relative_to(root).as_posix())

    wasm_bytes = 0
    raw_sizes = payload.get("sizes")
    if isinstance(raw_sizes, dict):
        wasm_meta = raw_sizes.get("gm_web_bg.wasm")
        if isinstance(wasm_meta, dict) and isinstance(wasm_meta.get("raw"), int):
            wasm_bytes = max(0, wasm_meta["raw"])
    if wasm_bytes == 0:
        wasm_rel = (
            raw_assets.get("gm_web_bg.wasm")
            if isinstance(raw_assets, dict)
            else (f"{bundle_hash}/gm_web_bg.wasm" if bundle_hash else None)
        )
        if isinstance(wasm_rel, str) and IMMUTABLE_BUNDLE_RE.match(wasm_rel):
            wasm_file = _safe_resolved_file(root, root / wasm_rel)
            if wasm_file is not None:
                try:
                    wasm_bytes = wasm_file.stat().st_size
                except OSError:
                    wasm_bytes = 0

    parsed = {
        "bundle_hash": bundle_hash,
        "media": media_urls,
        "fonts": font_urls,
        "shared": shared_urls,
        "precache_bundle": precache_bundle,
        "wasm_bytes": wasm_bytes,
    }
    with _STATIC_CACHE_LOCK:
        _MANIFEST_CACHE = (sig, parsed)
    return {
        "bundle_hash": bundle_hash,
        "media": dict(media_urls),
        "fonts": dict(font_urls),
        "shared": dict(shared_urls),
        "precache_bundle": list(precache_bundle),
        "wasm_bytes": wasm_bytes,
    }


def _read_manifest_media(root: Path) -> dict[str, str]:
    """Reads validated immutable media URLs from `manifest.json`."""
    return dict(_read_manifest_data(root)["media"])


def _read_manifest_fonts(root: Path) -> dict[str, str]:
    """Reads validated immutable startup font URLs from `manifest.json`."""
    return dict(_read_manifest_data(root)["fonts"])


def _read_manifest_shared(root: Path) -> dict[str, str]:
    """Reads validated immutable `/rune-app/shared/<sha16>/...` URLs from `manifest.json`."""
    return dict(_read_manifest_data(root)["shared"])


def _build_web_asset_urls(
    root: Path, asset_urls: dict[str, str] | None
) -> dict[str, str]:
    """Builds the static asset URL map consumed by `gm_web` (immutable `/assets/<sha256>/...`
    plus staged 384x384 APNGs and startup WOFF2 fonts under `/rune-app/shared/<sha16>/...`
    or legacy `/rune-app/<bundle_hash>/...`)."""
    mapped: dict[str, str] = {}
    if asset_urls:
        for name, url in asset_urls.items():
            if (
                not isinstance(name, str)
                or not isinstance(url, str)
                or not url.startswith("/assets/")
                or name.startswith("icons/app-")
                or not name.endswith(_WEB_ASSET_SUFFIXES)
            ):
                continue
            mapped[name] = url
    manifest_data = _read_manifest_data(root)
    mapped.update(manifest_data["media"])
    mapped.update(manifest_data["fonts"])
    mapped.update(manifest_data["shared"])
    return mapped


def _build_precache_urls(
    root: Path,
    web_assets: dict[str, str],
    asset_urls: dict[str, str] | None = None,
) -> list[str]:
    """Builds the deterministic list of immutable startup URLs for Visit #1 SW warming."""
    urls: list[str] = []
    seen: set[str] = set()

    def _add(url: str | None) -> None:
        if not isinstance(url, str) or not url.startswith("/") or url in seen:
            return
        seen.add(url)
        urls.append(url)

    manifest_data = _read_manifest_data(root)
    for url in manifest_data["precache_bundle"]:
        _add(url)
    # Include only startup WOFF2 fonts actually staged in `manifest.json`/`shared/`
    # (never dead/unstaged legacy fonts like `fonts/lora-italic.woff2`) and the app icon;
    # optional pixel/CJK fonts and non-active desk APNG variants stay lazy so Visit #1
    # never downloads unused assets.
    staged_fonts = manifest_data["fonts"]
    staged_shared = manifest_data["shared"]
    for key in ("fonts/ebgaramond-regular.woff2",):
        _add(staged_fonts.get(key) or staged_shared.get(key))
    for key in sorted(staged_fonts):
        _add(staged_fonts[key])
    # Warm core sibling navigation icons so switching pages never pops in missing icons.
    for key in (
        "icons/desk-morning.svg",
        "icons/desk-evening.svg",
        "icons/desk-schedule.svg",
        "icons/desk-secretary.svg",
        "icons/desk-letters.svg",
    ):
        _add(web_assets.get(key))
    if asset_urls:
        icon_url = asset_urls.get("icons/app-32.png")
        if isinstance(icon_url, str) and icon_url.startswith("/assets/"):
            _add(icon_url)
    return urls


def render_shell(
    csrf: str | None,
    language: str,
    *,
    appearance: dict[str, str] | None = None,
    default_route: str | None = None,
    is_offline: bool = False,
    asset_urls: dict[str, str] | None = None,
    timezone: str | None = None,
    now: datetime | None = None,
) -> bytes:
    """Renders the staged `gm_web` HTML shell with per-request CSRF, appearance, route, asset map, and lang."""
    root = dist_dir()
    index = root / "index.html"
    if index.is_symlink() or not index.is_file():
        raise FileNotFoundError("Rune web shell not available")
    text = index.read_text(encoding="utf-8")
    token = "" if is_offline or not csrf else html.escape(csrf, quote=True)
    text = text.replace("__GM_CSRF__", token)
    style = (appearance or {}).get("style", "soft")
    day = (appearance or {}).get("day", "morning-sky")
    night = (appearance or {}).get("night", "starry")
    appearance_str = (
        html.escape(f"{style}.{day}.{night}", quote=True) if appearance else ""
    )
    text = text.replace("__GM_APPEARANCE__", appearance_str)
    route_str = html.escape(default_route or "", quote=True)
    text = text.replace("__GM_DEFAULT_ROUTE__", route_str)
    web_assets = _build_web_asset_urls(root, asset_urls)
    asset_map_json = html.escape(
        json.dumps(web_assets, separators=(",", ":"), sort_keys=True), quote=True
    )
    text = text.replace("__GM_ASSET_URLS__", asset_map_json)
    manifest_data = _read_manifest_data(root)
    bundle_hash = html.escape(str(manifest_data["bundle_hash"]), quote=True)
    wasm_bytes = str(int(manifest_data["wasm_bytes"]))
    if "__GM_WASM_BYTES__" in text:
        text = text.replace("__GM_WASM_BYTES__", wasm_bytes)
    elif 'name="gm-wasm-bytes"' not in text:
        text = text.replace(
            "</head>",
            f'<meta name="gm-wasm-bytes" content="{wasm_bytes}" /></head>',
            1,
        )
    if "__GM_BUNDLE_HASH__" in text:
        text = text.replace("__GM_BUNDLE_HASH__", bundle_hash)
    elif 'name="gm-bundle-hash"' not in text:
        text = text.replace(
            "</head>",
            f'<meta name="gm-bundle-hash" content="{bundle_hash}" /></head>',
            1,
        )
    precache_urls = _build_precache_urls(root, web_assets, asset_urls)
    precache_json = html.escape(
        json.dumps(precache_urls, separators=(",", ":")), quote=True
    )
    if "__GM_PRECACHE_URLS__" in text:
        text = text.replace("__GM_PRECACHE_URLS__", precache_json)
    elif 'name="gm-precache-urls"' not in text:
        text = text.replace(
            "</head>",
            f'<meta name="gm-precache-urls" content="{precache_json}" /></head>',
            1,
        )
    if asset_urls and isinstance(asset_urls.get("icons/app-32.png"), str):
        icon_url = html.escape(asset_urls["icons/app-32.png"], quote=True)
        text = text.replace('href="/icons/app-32.png"', f'href="{icon_url}"')
    lang_code = html.escape(language or "en", quote=True)
    route_raw = (default_route or "").strip()
    if route_raw in ("/gn", "/offline/gn") or route_raw.endswith("/gn"):
        edition = "gn"
    elif route_raw in (
        "",
        "/",
        "/index.html",
        "/gm",
        "/offline/gm",
    ) or route_raw.endswith("/gm"):
        edition = "gm"
    else:
        # Secondary routes (`/chat`, `/schedule`, `/letters`, `/about-me`, `/initialize`)
        # follow GoodMorning's local-clock day/night window so `#gm-boot-shell` never flashes Day at night.
        edition = clock_theme(timezone, now)["theme"]
    html_attrs = (
        f'<html lang="{lang_code}" '
        f'data-edition="{edition}" '
        f'data-style="{html.escape(style, quote=True)}" '
        f'data-day-scheme="{html.escape(day, quote=True)}" '
        f'data-night-scheme="{html.escape(night, quote=True)}"'
    )
    text = text.replace('<html lang="en"', html_attrs, 1)
    is_zh = (language or "").lower().startswith("zh")
    boot_subtitle = (
        "专属你的温暖私人秘书" if is_zh else "A personal secretary just for you"
    )
    boot_status = "正在加载 GoodMorning…" if is_zh else "Loading GoodMorning…"
    boot_hint = (
        "首次打开会缓存应用，之后打开与切换页面都会瞬间完成。"
        if is_zh
        else "First visit caches the app so every page opens instantly next time."
    )
    recovery_prefix = "加载时间较长？" if is_zh else "Still loading?"
    recovery_link = "打开经典 HTML 视图" if is_zh else "Open classic HTML view"
    text = text.replace("__GM_BOOT_SUBTITLE__", boot_subtitle)
    text = text.replace("__GM_BOOT_STATUS__", boot_status)
    text = text.replace("__GM_BOOT_HINT__", boot_hint)
    text = text.replace("__GM_BOOT_RECOVERY_PREFIX__", recovery_prefix)
    text = text.replace("__GM_BOOT_RECOVERY_LINK__", recovery_link)
    return text.encode("utf-8")


def _safe_resolved_file(root: Path, candidate: Path) -> Path | None:
    if candidate.is_symlink():
        return None
    try:
        resolved = candidate.resolve(strict=True)
    except OSError:
        return None
    if not resolved.is_file():
        return None
    try:
        resolved.relative_to(root)
    except ValueError:
        return None
    return resolved


def read_static_asset(
    rel_path: str, accept_encoding: str = ""
) -> tuple[bytes, str, bool, str | None, str] | None:
    """Reads a validated static asset from `dist_dir()`.

    Returns `(data, mime, is_immutable, content_encoding, etag)` where `content_encoding` is
    `"br"` or `"gzip"` when a precompressed sidecar matches `accept_encoding`, else `None`.
    """
    if ".." in rel_path or rel_path.startswith("/") or "\\" in rel_path:
        return None
    root = dist_dir()
    if not root.is_dir() or root.is_symlink():
        return None
    is_immutable = bool(
        IMMUTABLE_BUNDLE_RE.match(rel_path) or SHARED_ASSET_REL_RE.fullmatch(rel_path)
    )
    if rel_path.startswith("shared/") and not SHARED_ASSET_REL_RE.fullmatch(rel_path):
        return None
    resolved = _safe_resolved_file(root, root / rel_path)
    search_root = root
    if resolved is None and rel_path == "boot-guard.js":
        # Stable unversioned mid-deploy recovery script: falls back to the repo copy
        # when an older staged dist directory does not contain `boot-guard.js` yet.
        fallback_dir = (
            ASSETS.parents[1] / "rust" / "crates" / "gm_web" / "web"
        ).resolve()
        resolved = _safe_resolved_file(fallback_dir, fallback_dir / "boot_guard.js")
        if resolved is not None:
            search_root = fallback_dir
            is_immutable = False
    if resolved is None and STAGED_MEDIA_REL_RE.fullmatch(rel_path):
        # Across redeploys, a long-lived tab may request an old `<16-hex>/media/<name>.png`
        # or `shared/<old-sha16>/media/<name>.png`. Fall back to the current staged manifest's
        # validated media file with `no-cache` (never immutable).
        media_name = rel_path.rsplit("/", 1)[-1]
        current_url = _read_manifest_media(root).get(
            media_name
        ) or _read_manifest_shared(root).get(media_name)
        if current_url and current_url.startswith("/rune-app/"):
            current_rel = current_url.removeprefix("/rune-app/")
            if STAGED_MEDIA_REL_RE.fullmatch(current_rel):
                resolved = _safe_resolved_file(root, root / current_rel)
                is_immutable = False
    if resolved is None and STAGED_FONT_REL_RE.fullmatch(rel_path):
        font_name = "fonts/" + rel_path.rsplit("/", 1)[-1]
        current_url = _read_manifest_fonts(root).get(
            font_name
        ) or _read_manifest_shared(root).get(font_name)
        if current_url and current_url.startswith("/rune-app/"):
            current_rel = current_url.removeprefix("/rune-app/")
            if STAGED_FONT_REL_RE.fullmatch(current_rel):
                resolved = _safe_resolved_file(root, root / current_rel)
                is_immutable = False
    if resolved is None and SHARED_ASSET_REL_RE.fullmatch(rel_path):
        shared_subpath = rel_path.split("/", 2)[2]
        shared_map = _read_manifest_shared(root)
        current_url = shared_map.get(shared_subpath) or shared_map.get(
            shared_subpath.rsplit("/", 1)[-1]
        )
        if current_url and current_url.startswith("/rune-app/"):
            current_rel = current_url.removeprefix("/rune-app/")
            if SHARED_ASSET_REL_RE.fullmatch(current_rel):
                resolved = _safe_resolved_file(root, root / current_rel)
                is_immutable = False
    if resolved is None:
        return None
    mime = _MIME_BY_SUFFIX.get(resolved.suffix.lower())
    if not mime:
        return None

    # Prefer build-time precompressed `.br` or `.gz` sidecar honoring Accept-Encoding q-values.
    encoding: str | None = None
    served_path = resolved
    ext_by_enc = {"br": ".br", "gzip": ".gz"}
    for enc in preferred_encodings(accept_encoding):
        sidecar = _safe_resolved_file(
            search_root, resolved.with_name(resolved.name + ext_by_enc[enc])
        )
        if sidecar is not None:
            served_path = sidecar
            encoding = enc
            break

    try:
        st = served_path.stat()
    except OSError:
        return None
    cache_key = (
        str(served_path),
        st.st_ino,
        st.st_mtime_ns,
        st.st_ctime_ns,
        st.st_size,
        encoding,
    )

    with _STATIC_CACHE_LOCK:
        cached = _STATIC_ASSET_CACHE.get(cache_key)
        if cached is not None:
            data, etag = cached
            return data, mime, is_immutable, encoding, etag
        inflight = _STATIC_INFLIGHT.get(cache_key)
        if inflight is None:
            loader = _InflightLoad()
            _STATIC_INFLIGHT[cache_key] = loader
        else:
            inflight.waiters += 1
            loader = None

    if inflight is not None:
        inflight.event.wait()
        if inflight.result is not None:
            data, etag = inflight.result
            return data, mime, is_immutable, encoding, etag
        return None

    assert loader is not None
    try:
        open_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
        try:
            fd = os.open(served_path, open_flags)
        except OSError:
            return None
        try:
            fst = os.fstat(fd)
            if not stat_mod.S_ISREG(fst.st_mode):
                return None
            fd_key = (
                str(served_path),
                fst.st_ino,
                fst.st_mtime_ns,
                fst.st_ctime_ns,
                fst.st_size,
                encoding,
            )
            with _STATIC_CACHE_LOCK:
                cached = _STATIC_ASSET_CACHE.get(fd_key)
                if cached is not None:
                    loader.result = cached
                    data, etag = cached
                    return data, mime, is_immutable, encoding, etag
                cached_etag = _STATIC_ETAG_CACHE.get(fd_key)
                if cached_etag is not None:
                    _STATIC_ETAG_CACHE.move_to_end(fd_key)
            with os.fdopen(fd, "rb") as fh:
                fd = -1
                data = fh.read()
                post_st = os.fstat(fh.fileno())
        except OSError:
            return None
        finally:
            if fd >= 0:
                os.close(fd)

        post_key = (
            str(served_path),
            post_st.st_ino,
            post_st.st_mtime_ns,
            post_st.st_ctime_ns,
            post_st.st_size,
            encoding,
        )
        stable = post_key == fd_key and len(data) == post_st.st_size
        if cached_etag is not None and stable:
            etag = cached_etag
        elif is_immutable and len(data) > _MAX_ASSET_ENTRY_BYTES:
            # Content-hashed `<16-hex>/...` assets above the byte-cache cap (e.g. uncompressed
            # ~18 MB `.wasm` identity fallback) skip hashing the entire payload on every miss.
            digest = hashlib.sha256(
                f"{rel_path}:{post_st.st_size}".encode()
            ).hexdigest()[:32]
            suffix = f"-{encoding}" if encoding else ""
            etag = f'"{digest}{suffix}"'
        else:
            digest = hashlib.sha256(data).hexdigest()[:32]
            suffix = f"-{encoding}" if encoding else ""
            etag = f'"{digest}{suffix}"'
        with _STATIC_CACHE_LOCK:
            # Drop stale versions of the same file path so rebuilds don't linger in RAM.
            path_str = str(served_path)
            for old_key in [
                key
                for key in list(_STATIC_ASSET_CACHE.items)
                if key[0] == path_str and key != post_key
            ]:
                old = _STATIC_ASSET_CACHE.items.pop(old_key, None)
                if old is not None:
                    _STATIC_ASSET_CACHE.size -= old[1]
            for old_key in [
                key
                for key in list(_STATIC_ETAG_CACHE)
                if key[0] == path_str and key != post_key
            ]:
                _STATIC_ETAG_CACHE.pop(old_key, None)

            if stable:
                _STATIC_ETAG_CACHE[post_key] = etag
                _STATIC_ETAG_CACHE.move_to_end(post_key)
                while len(_STATIC_ETAG_CACHE) > _MAX_ETAG_CACHE_ENTRIES:
                    _STATIC_ETAG_CACHE.popitem(last=False)
                if len(data) <= _MAX_ASSET_ENTRY_BYTES:
                    _STATIC_ASSET_CACHE.put(post_key, (data, etag), len(data))
            loader.result = (data, etag)
        return data, mime, is_immutable, encoding, etag
    finally:
        with _STATIC_CACHE_LOCK:
            done = _STATIC_INFLIGHT.pop(cache_key, None)
            if done is not None:
                done.event.set()
