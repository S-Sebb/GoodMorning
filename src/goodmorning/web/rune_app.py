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
    r"/rune-app/((?:[0-9a-f]{16}/)?(?:snippets/(?:[A-Za-z0-9_-]+/)+)?[A-Za-z0-9_.-]+\.(?:wasm|js|css|json|ttf)|[0-9a-f]{16}/media/[A-Za-z0-9_.-]+\.png|[0-9a-f]{16}/fonts/[A-Za-z0-9_.-]+\.woff2)"
)
# Only files nested inside a content-hashed 16-hex `<bundle_hash>/` directory receive
# 1-year `immutable` caching; unhashed top-level paths always stay `no-cache`.
IMMUTABLE_BUNDLE_RE = re.compile(r"^[0-9a-f]{16}/")
STAGED_MEDIA_REL_RE = re.compile(r"^[0-9a-f]{16}/media/[A-Za-z0-9_.-]+\.png$")
STAGED_FONT_REL_RE = re.compile(r"^[0-9a-f]{16}/fonts/[A-Za-z0-9_.-]+\.woff2$")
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
    ".ttf": "font/ttf",
    ".woff2": "font/woff2",
}

_WEB_ASSET_SUFFIXES = (".woff2", ".svg", ".webp", ".png")
_MANIFEST_MEDIA_CACHE: tuple[tuple[str, int, int, int, int], dict[str, str]] | None = (
    None
)
_MANIFEST_FONTS_CACHE: tuple[tuple[str, int, int, int, int], dict[str, str]] | None = (
    None
)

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
    """Clears cached Rune static asset bytes and ETags."""
    global _MANIFEST_MEDIA_CACHE, _MANIFEST_FONTS_CACHE
    with _STATIC_CACHE_LOCK:
        _STATIC_ASSET_CACHE.items.clear()
        _STATIC_ASSET_CACHE.size = 0
        _STATIC_ETAG_CACHE.clear()
        _MANIFEST_MEDIA_CACHE = None
        _MANIFEST_FONTS_CACHE = None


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


def accepts_encoding(header: str, name: str) -> bool:
    """RFC 9110 Accept-Encoding check for a specific encoding (`br`, `gzip`) with q-value support."""
    if not header:
        return False
    encodings: dict[str, float] = {}
    for part in header.lower().split(","):
        token, *params = part.strip().split(";")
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
    if name in encodings:
        return encodings[name] > 0.0
    return encodings.get("*", 0.0) > 0.0


def _read_manifest_media(root: Path) -> dict[str, str]:
    """Reads validated immutable `/rune-app/<bundle_hash>/media/*.png` URLs from `manifest.json`."""
    global _MANIFEST_MEDIA_CACHE
    manifest = root / "manifest.json"
    if manifest.is_symlink() or not manifest.is_file():
        return {}
    try:
        st = manifest.stat()
    except OSError:
        return {}
    sig = (str(manifest), st.st_ino, st.st_mtime_ns, st.st_ctime_ns, st.st_size)
    with _STATIC_CACHE_LOCK:
        if _MANIFEST_MEDIA_CACHE is not None and _MANIFEST_MEDIA_CACHE[0] == sig:
            return dict(_MANIFEST_MEDIA_CACHE[1])
    media_urls: dict[str, str] = {}
    try:
        payload = json.loads(manifest.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        payload = {}
    raw_media = payload.get("media") if isinstance(payload, dict) else None
    if isinstance(raw_media, dict):
        for name, rel in raw_media.items():
            if (
                isinstance(name, str)
                and isinstance(rel, str)
                and STAGED_MEDIA_REL_RE.fullmatch(rel)
                and _safe_resolved_file(root, root / rel) is not None
            ):
                media_urls[name] = f"/rune-app/{rel}"
    with _STATIC_CACHE_LOCK:
        _MANIFEST_MEDIA_CACHE = (sig, dict(media_urls))
    return media_urls


def _read_manifest_fonts(root: Path) -> dict[str, str]:
    """Reads validated immutable `/rune-app/<bundle_hash>/fonts/*.woff2` URLs from `manifest.json`."""
    global _MANIFEST_FONTS_CACHE
    manifest = root / "manifest.json"
    if manifest.is_symlink() or not manifest.is_file():
        return {}
    try:
        st = manifest.stat()
    except OSError:
        return {}
    sig = (str(manifest), st.st_ino, st.st_mtime_ns, st.st_ctime_ns, st.st_size)
    with _STATIC_CACHE_LOCK:
        if _MANIFEST_FONTS_CACHE is not None and _MANIFEST_FONTS_CACHE[0] == sig:
            return dict(_MANIFEST_FONTS_CACHE[1])
    font_urls: dict[str, str] = {}
    try:
        payload = json.loads(manifest.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        payload = {}
    raw_fonts = payload.get("fonts") if isinstance(payload, dict) else None
    if isinstance(raw_fonts, dict):
        for name, rel in raw_fonts.items():
            if (
                isinstance(name, str)
                and isinstance(rel, str)
                and STAGED_FONT_REL_RE.fullmatch(rel)
                and _safe_resolved_file(root, root / rel) is not None
            ):
                font_urls[name] = f"/rune-app/{rel}"
    with _STATIC_CACHE_LOCK:
        _MANIFEST_FONTS_CACHE = (sig, dict(font_urls))
    return font_urls


def _build_web_asset_urls(
    root: Path, asset_urls: dict[str, str] | None
) -> dict[str, str]:
    """Builds the static asset URL map consumed by `gm_web` (immutable `/assets/<sha256>/...`
    plus staged 384x384 `/rune-app/<bundle_hash>/media/...` APNG and `/rune-app/<bundle_hash>/fonts/...` overrides)."""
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
    # Prefer staged 384x384 immutable web APNGs and startup WOFF2 fonts under `/rune-app/<bundle_hash>/`.
    mapped.update(_read_manifest_media(root))
    mapped.update(_read_manifest_fonts(root))
    return mapped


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
    boot_status = "正在打开你的书桌…" if is_zh else "Opening your desk…"
    recovery_prefix = "加载时间较长？" if is_zh else "Still loading?"
    recovery_link = "打开经典 HTML 视图" if is_zh else "Open classic HTML view"
    text = text.replace("__GM_BOOT_SUBTITLE__", boot_subtitle)
    text = text.replace("__GM_BOOT_STATUS__", boot_status)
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
    is_immutable = bool(IMMUTABLE_BUNDLE_RE.match(rel_path))
    resolved = _safe_resolved_file(root, root / rel_path)
    if resolved is None and STAGED_MEDIA_REL_RE.fullmatch(rel_path):
        # Across redeploys, a long-lived tab may request an old `<16-hex>/media/<name>.png`.
        # Fall back to the current staged bundle's validated media file with `no-cache` (never immutable).
        media_name = rel_path.rsplit("/", 1)[-1]
        current_url = _read_manifest_media(root).get(media_name)
        if current_url and current_url.startswith("/rune-app/"):
            current_rel = current_url.removeprefix("/rune-app/")
            if STAGED_MEDIA_REL_RE.fullmatch(current_rel):
                resolved = _safe_resolved_file(root, root / current_rel)
                is_immutable = False
    if resolved is None and STAGED_FONT_REL_RE.fullmatch(rel_path):
        font_name = "fonts/" + rel_path.rsplit("/", 1)[-1]
        current_url = _read_manifest_fonts(root).get(font_name)
        if current_url and current_url.startswith("/rune-app/"):
            current_rel = current_url.removeprefix("/rune-app/")
            if STAGED_FONT_REL_RE.fullmatch(current_rel):
                resolved = _safe_resolved_file(root, root / current_rel)
                is_immutable = False
    if resolved is None:
        return None
    mime = _MIME_BY_SUFFIX.get(resolved.suffix.lower())
    if not mime:
        return None

    # Prefer build-time precompressed `.br` or `.gz` sidecar directly from disk.
    encoding: str | None = None
    served_path = resolved
    for enc, ext in (("br", ".br"), ("gzip", ".gz")):
        if accepts_encoding(accept_encoding, enc):
            sidecar = _safe_resolved_file(root, resolved.with_name(resolved.name + ext))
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
