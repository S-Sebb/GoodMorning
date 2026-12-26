"""Additive serving helpers for GoodMorning's Rune Web WASM shell (`gm_web`).

Keeps 100% of existing HTML routes untouched unless staged `gm_web` artifacts exist AND the
caller opts in via `?ui=rune` or `GM_UI=rune`. Static bundle files under `/rune-app/` are
validated strictly against traversal and served with immutable caching when content-hashed.
"""

from __future__ import annotations

import html
import os
import re
from pathlib import Path
from urllib.parse import parse_qs

from goodmorning.briefings.briefing_web import ASSETS

RUNE_APP_ROUTE = re.compile(
    r"/rune-app/((?:snippets/(?:[A-Za-z0-9_-]+/)+)?[A-Za-z0-9_.-]+\.(?:wasm|js|css|json))"
)
HASHED_ASSET_RE = re.compile(
    r"(?:\.[0-9a-f]{16}\.(?:wasm|js|css)$|^snippets/[A-Za-z0-9_-]+-[0-9a-f]{16}/.*\.js$)"
)
RUNE_PAGE_ROUTES = re.compile(
    r"^(?:/|/index\.html|/(?:offline/)?(?:gm|gn)|/schedule|/chat|/letters(?:/\d{4}-\d{2}-\d{2})?|/about-me|/initialize|/d/\d{4}-\d{2}-\d{2}/(?:gm|gn))$"
)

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
}


def dist_dir() -> Path:
    """Returns the configured directory containing staged `gm_web` WASM artifacts."""
    override = os.environ.get("GM_RUNE_APP_DIR", "").strip()
    if override:
        return Path(override).expanduser().resolve()
    # ASSETS is `<repo>/assets/web` -> parents[1] is `<repo>`.
    return (ASSETS.parents[1] / "rust" / "web-dist" / "app").resolve()


def is_available() -> bool:
    """True when staged `gm_web` artifacts (`index.html` + `gm_web.js`) exist safely on disk."""
    root = dist_dir()
    index = root / "index.html"
    glue = root / "gm_web.js"
    return (
        root.is_dir()
        and not root.is_symlink()
        and index.is_file()
        and not index.is_symlink()
        and glue.is_file()
        and not glue.is_symlink()
    )


def wants_rune_ui(query_string: str) -> bool:
    """True when the request should render the Rune Web WASM shell instead of legacy HTML."""
    query = parse_qs(query_string, keep_blank_values=True)
    explicit = query.get("ui")
    if explicit:
        choice = explicit[0].strip().lower()
        if choice == "html":
            return False
        if choice == "rune":
            return is_available()
    env_mode = os.environ.get("GM_UI", "").strip().lower()
    if env_mode == "rune":
        return is_available()
    return False


def render_shell(
    csrf: str | None,
    language: str,
    *,
    appearance: dict[str, str] | None = None,
    is_offline: bool = False,
) -> bytes:
    """Renders the staged `gm_web` HTML shell with per-request CSRF, appearance, and language."""
    root = dist_dir()
    index = root / "index.html"
    if index.is_symlink() or not index.is_file():
        raise FileNotFoundError("Rune web shell not available")
    text = index.read_text(encoding="utf-8")
    token = "" if is_offline or not csrf else html.escape(csrf, quote=True)
    text = text.replace("__GM_CSRF__", token)
    appearance_str = ""
    if appearance:
        style = appearance.get("style", "soft")
        day = appearance.get("day", "morning-sky")
        night = appearance.get("night", "starry")
        appearance_str = html.escape(f"{style}.{day}.{night}", quote=True)
    text = text.replace("__GM_APPEARANCE__", appearance_str)
    lang_code = html.escape(language or "en", quote=True)
    text = text.replace('<html lang="en"', f'<html lang="{lang_code}"', 1)
    return text.encode("utf-8")


def read_static_asset(rel_path: str) -> tuple[bytes, str, bool] | None:
    """Reads a validated static asset from `dist_dir()`, returning `(data, mime, is_immutable)`."""
    if ".." in rel_path or rel_path.startswith("/") or "\\" in rel_path:
        return None
    root = dist_dir()
    if not root.is_dir() or root.is_symlink():
        return None
    candidate = root / rel_path
    try:
        resolved = candidate.resolve(strict=True)
    except OSError:
        return None
    if not resolved.is_file() or candidate.is_symlink():
        return None
    try:
        resolved.relative_to(root)
    except ValueError:
        return None
    mime = _MIME_BY_SUFFIX.get(resolved.suffix.lower())
    if not mime:
        return None
    is_immutable = bool(HASHED_ASSET_RE.search(rel_path))
    return resolved.read_bytes(), mime, is_immutable
