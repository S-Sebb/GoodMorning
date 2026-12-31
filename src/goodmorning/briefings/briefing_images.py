"""Opt-in public article preview caching. Never use browser cookies or hotlink."""

import hashlib
import http.client
import io
import ipaddress
import json
import os
import re
import socket
import sqlite3
import ssl
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import quote, urljoin, urlsplit, urlunsplit

from goodmorning.runtime_files import atomic_text, runtime_lock

# Some publishers (NPR, CBC) stall every non-browser request for pages and images
# alike; the owner chose a browser User-Agent. Still no cookies and public HTTPS only.
PREVIEW_USER_AGENT = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36"
MAX_PREVIEW_URLS = 48
HTML_ACCEPT = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"
IMAGE_ACCEPT = "image/avif,image/webp,image/*,*/*;q=0.8"
ACCEPT_LANGUAGE = "en-US,en;q=0.9"
_JSONLD_SCRIPT_LIMIT = 131_072
_JSONLD_TOTAL_LIMIT = 262_144
_TRANSIENT_BACKOFF_SECS = 60
_DETERMINISTIC_BACKOFF_SECS = 3600


def object_name(entry):
    if not isinstance(entry, dict) or entry.get("status") != "cached":
        return None
    digest = entry.get("sha256")
    if (
        not isinstance(digest, str)
        or len(digest) != 64
        or any(c not in "0123456789abcdef" for c in digest)
    ):
        return None
    return digest + ".webp" if entry.get("file") == digest + ".webp" else None


def checked_image(asset, digest):
    if (
        not asset.is_file()
        or asset.is_symlink()
        or asset.parent.is_symlink()
        or asset.stat().st_size > 1_000_000
    ):
        return None
    data = asset.read_bytes()
    if (
        hashlib.sha256(data).hexdigest() != digest
        or not data.startswith(b"RIFF")
        or data[8:12] != b"WEBP"
    ):
        return None
    return data


def store_image(directory, name, data):
    target = directory / name
    if target.is_symlink():
        raise ValueError("Refusing symlinked preview file")
    if target.exists():
        if checked_image(target, name[:64]) is None:
            raise ValueError(
                "Existing image object is corrupt; preserved without replacement"
            )
        return
    fd, tmp_name = tempfile.mkstemp(
        prefix=f".{name}.", suffix=".tmp", dir=str(directory)
    )
    tmp = Path(tmp_name)
    try:
        try:
            os.fchmod(fd, 0o600)
            handle = os.fdopen(fd, "wb")
        except BaseException:
            os.close(fd)
            raise
        with handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        if target.is_symlink():
            raise ValueError("Refusing symlinked preview file")
        if target.exists():
            if checked_image(target, name[:64]) is None:
                raise ValueError(
                    "Existing image object is corrupt; preserved without replacement"
                )
            return
        os.replace(tmp, target)
    finally:
        tmp.unlink(missing_ok=True)


def thumbnail_dimensions(width, height):
    scale = min(320 / width, 240 / height, 1)
    return max(1, round(width * scale)), max(1, round(height * scale))


def small_preview(data):
    """A bounded, in-memory derivative; keep the original image on disk once."""
    from PIL import Image

    try:
        image = Image.open(io.BytesIO(data))
    except Image.DecompressionBombError as error:
        raise ValueError("Preview dimensions exceed the normalized bound") from error
    with image:
        if (
            image.format != "WEBP"
            or not 0 < image.width <= 640
            or not 0 < image.height <= 480
        ):
            raise ValueError("Not a normalized publisher preview")
        size = thumbnail_dimensions(image.width, image.height)
        if size == image.size:
            return data
        image = image.convert("RGB").resize(size, Image.Resampling.LANCZOS)
        output = io.BytesIO()
        image.save(output, format="WEBP", quality=84)
        return output.getvalue()


def shared_catalog(directory):
    if directory.is_symlink() or directory.resolve() != directory:
        raise ValueError("Refusing symlinked shared image store")
    directory.mkdir(parents=True, exist_ok=True, mode=0o700)
    path = directory / "catalog.sqlite"
    if path.is_symlink():
        raise ValueError("Refusing symlinked image catalog")
    connection = sqlite3.connect(str(path))
    connection.execute(
        "CREATE TABLE IF NOT EXISTS previews (url TEXT PRIMARY KEY, entry TEXT NOT NULL)"
    )
    path.chmod(0o600)
    return connection


def _extract_jsonld_image_value(value, depth=0):
    if depth > 8:
        return None
    if isinstance(value, str):
        text = value.strip()
        return text or None
    if isinstance(value, dict):
        for key in ("url", "contentUrl"):
            candidate = _extract_jsonld_image_value(value.get(key), depth + 1)
            if candidate:
                return candidate
        return None
    if isinstance(value, list):
        for item in value:
            candidate = _extract_jsonld_image_value(item, depth + 1)
            if candidate:
                return candidate
    return None


def _extract_jsonld_image(node, depth=0):
    if depth > 8:
        return None
    if isinstance(node, list):
        for item in node:
            candidate = _extract_jsonld_image(item, depth + 1)
            if candidate:
                return candidate
        return None
    if isinstance(node, dict):
        if "image" in node:
            candidate = _extract_jsonld_image_value(node["image"], depth + 1)
            if candidate:
                return candidate
        if "@graph" in node:
            candidate = _extract_jsonld_image(node["@graph"], depth + 1)
            if candidate:
                return candidate
    return None


class PreviewMetadata(HTMLParser):
    def __init__(self):
        super().__init__()
        self.found = {}
        self._in_jsonld = False
        self._jsonld_buf = []
        self._jsonld_len = 0
        self._jsonld_total = 0
        self._jsonld_oversized = False

    @property
    def image(self):
        for key in (
            "og:image:secure_url",
            "og:image",
            "twitter:image",
            "link:image_src",
            "jsonld:image",
        ):
            if value := self.found.get(key):
                return value
        return None

    @property
    def alt(self):
        return self.found.get("og:image:alt", "Publisher article preview")[:300]

    def handle_starttag(self, tag, attrs):
        values = {name: value or "" for name, value in attrs}
        if tag == "meta":
            key = (values.get("property") or values.get("name") or "").lower()
            content = values.get("content", "").strip()
            # The first image is the publisher's main choice; later ones are alternates.
            if content and key in (
                "og:image",
                "og:image:secure_url",
                "twitter:image",
                "og:image:alt",
            ):
                self.found.setdefault(key, content)
            return
        if tag == "link":
            rels = values.get("rel", "").lower().split()
            href = values.get("href", "").strip()
            if href and "image_src" in rels:
                self.found.setdefault("link:image_src", href)
            return
        if tag == "script":
            script_type = values.get("type", "").split(";", 1)[0].strip().lower()
            if (
                script_type == "application/ld+json"
                and "jsonld:image" not in self.found
                and self._jsonld_total < _JSONLD_TOTAL_LIMIT
            ):
                self._in_jsonld = True
                self._jsonld_buf = []
                self._jsonld_len = 0
                self._jsonld_oversized = False

    def handle_data(self, data):
        if not self._in_jsonld or self._jsonld_oversized:
            return
        self._jsonld_len += len(data)
        self._jsonld_total += len(data)
        if (
            self._jsonld_len > _JSONLD_SCRIPT_LIMIT
            or self._jsonld_total > _JSONLD_TOTAL_LIMIT
        ):
            self._jsonld_oversized = True
            self._jsonld_buf.clear()
            return
        self._jsonld_buf.append(data)

    def handle_endtag(self, tag):
        if tag != "script" or not self._in_jsonld:
            return
        self._in_jsonld = False
        if self._jsonld_oversized or "jsonld:image" in self.found:
            self._jsonld_buf.clear()
            return
        raw = "".join(self._jsonld_buf).strip()
        self._jsonld_buf.clear()
        if not raw:
            return
        try:
            parsed = json.loads(raw)
        except (ValueError, RecursionError):
            return
        if image := _extract_jsonld_image(parsed):
            self.found.setdefault("jsonld:image", image)


def page_text(page, content_type):
    """Many Chinese publishers still serve GBK; decoding as UTF-8 garbles the alt text."""
    match = re.search(
        rb"""charset=["']?([A-Za-z0-9_-]+)""",
        content_type.encode("latin-1", "replace") + b" " + page[:4096],
        re.IGNORECASE,
    )
    try:
        return page.decode(match[1].decode() if match else "utf-8", errors="replace")
    except LookupError:
        return page.decode("utf-8", errors="replace")


def ascii_url(url):
    """Publishers link raw non-ASCII paths (common for Chinese sites); HTTP needs them percent-encoded."""
    parts = urlsplit(url)
    try:
        port = parts.port
    except ValueError as exc:
        raise ValueError("Preview fetch requires public HTTPS") from exc
    if (
        parts.scheme != "https"
        or not parts.hostname
        or parts.username is not None
        or parts.password is not None
        or port not in (None, 443)
    ):
        raise ValueError("Preview fetch requires public HTTPS")
    netloc = (
        parts.netloc
        if parts.netloc.isascii()
        else parts.hostname.encode("idna").decode("ascii")
        + (f":{port}" if port is not None else "")
    )
    return urlunsplit(
        (
            parts.scheme,
            netloc,
            quote(parts.path, safe="/%:@!$&'()*+,;=~"),
            quote(parts.query, safe="/%:@!$&'()*+,;=~?"),
            "",
        )
    )


def public_target(url):
    parts = urlsplit(url)
    if (
        parts.scheme != "https"
        or not parts.hostname
        or parts.username is not None
        or parts.password is not None
        or parts.port not in (None, 443)
    ):
        raise ValueError("Preview fetch requires public HTTPS")
    addresses = socket.getaddrinfo(parts.hostname, 443, type=socket.SOCK_STREAM)
    if not addresses or any(
        not ipaddress.ip_address(item[4][0]).is_global for item in addresses
    ):
        raise ValueError("Private or non-global preview destination refused")
    return parts, addresses[0][4][0]


class PinnedHTTPS(http.client.HTTPSConnection):
    def __init__(self, host, address, timeout):
        super().__init__(host, timeout=timeout, context=ssl.create_default_context())
        self.address = address

    def connect(self):
        connection = socket.create_connection((self.address, 443), self.timeout)
        try:
            self.sock = self._context.wrap_socket(connection, server_hostname=self.host)
        except Exception:
            connection.close()
            raise


class BudgetExhausted(TimeoutError):
    """The shared preview budget ran out; unlike a socket timeout, not the publisher's fault."""


class PublisherStatus(ValueError):
    def __init__(self, status):
        super().__init__(f"Publisher returned HTTP {status}")
        self.status = status


class _HostRefused(ValueError):
    def __init__(self, backoff):
        super().__init__("Publisher refused an earlier preview request in this run")
        self.backoff = backoff


def refused(error):
    """A publisher that stalls or rate-limits one request will treat the next one the same."""
    return (
        isinstance(error, TimeoutError) and not isinstance(error, BudgetExhausted)
    ) or (isinstance(error, PublisherStatus) and error.status in (403, 429))


def _failure_backoff_seconds(error):
    """Return backoff duration in seconds, or None when BudgetExhausted should not persist."""
    if isinstance(error, BudgetExhausted):
        return None
    if isinstance(error, _HostRefused):
        return error.backoff
    if isinstance(error, (TimeoutError, OSError, http.client.HTTPException)):
        return _TRANSIENT_BACKOFF_SECS
    if isinstance(error, PublisherStatus) and error.status >= 500:
        return _TRANSIENT_BACKOFF_SECS
    return _DETERMINISTIC_BACKOFF_SECS


def fetch_public(url, limit, deadline, accept=HTML_ACCEPT):
    for _ in range(4):
        if deadline <= time.monotonic():
            raise BudgetExhausted("Article preview budget exhausted")
        url = ascii_url(url)
        parts, address = public_target(url)
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise BudgetExhausted("Article preview budget exhausted")
        connection = PinnedHTTPS(parts.hostname, address, min(remaining, 8))
        try:
            path = parts.path or "/"
            if parts.query:
                path += "?" + parts.query
            headers = {
                "User-Agent": PREVIEW_USER_AGENT,
                "Accept-Encoding": "identity",
                "Accept-Language": ACCEPT_LANGUAGE,
            }
            if accept:
                headers["Accept"] = accept
            connection.request("GET", path, headers=headers)
            response = connection.getresponse()
            if response.status in (301, 302, 303, 307, 308):
                location = response.getheader("Location")
                if not location:
                    raise ValueError("Missing redirect destination")
                url = urljoin(url, location)
                continue
            if response.status != 200:
                raise PublisherStatus(response.status)
            length = response.getheader("Content-Length")
            if length and int(length) > limit:
                raise ValueError("Publisher asset too large")
            chunks, size = [], 0
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise BudgetExhausted("Article preview budget exhausted")
                connection.sock.settimeout(
                    min(remaining, 8)
                ) if connection.sock else None
                chunk = response.read(min(65536, limit + 1 - size))
                if not chunk:
                    break
                chunks.append(chunk)
                size += len(chunk)
                if size > limit:
                    raise ValueError("Publisher asset too large")
            return b"".join(chunks), response.getheader("Content-Type", ""), url
        finally:
            connection.close()
    raise ValueError("Too many publisher redirects")


def cache_previews(urls, directory, shared_directory=None, hints=None, direct=False):
    """Serialize date manifests; successes persist, transient failures retry after 60s,
    deterministic misses after one hour, and budget exhaustion is not persisted.
    hints maps article URLs to image URLs their news feed supplied; direct URLs are images themselves."""
    if directory.is_symlink() or directory.resolve() != directory:
        raise ValueError("Refusing symlinked preview cache")
    directory.mkdir(parents=True, exist_ok=True, mode=0o700)
    if (directory / ".images.lock").is_symlink():
        raise ValueError("Refusing symlinked preview lock")
    with runtime_lock(directory, ".images.lock"):
        return collect_previews(urls, directory, shared_directory, hints, direct)


def collect_previews(urls, directory, shared_directory, hints=None, direct=False):
    """At most 48 articles, four workers, 18s/item within a shared 24s network budget."""
    from PIL import Image, ImageOps

    directory.mkdir(parents=True, exist_ok=True, mode=0o700)
    manifest_path = directory / "manifest.json"
    if directory.is_symlink() or manifest_path.is_symlink():
        raise ValueError("Refusing symlinked preview cache")
    if manifest_path.exists() and manifest_path.stat().st_size > 100_000:
        raise ValueError("Preview manifest exceeds its limit; preserve it")
    old = json.loads(manifest_path.read_text()) if manifest_path.exists() else {}
    if not isinstance(old, dict):
        raise ValueError(
            "Invalid preview manifest; preserve it before repairing the cache"
        )
    urls = list(dict.fromkeys(urls))[:MAX_PREVIEW_URLS]
    budget = time.monotonic() + 24
    reusable = {}
    if shared_directory:
        with closing(shared_catalog(shared_directory)) as catalog, catalog:
            for url in urls:
                row = catalog.execute(
                    "SELECT entry FROM previews WHERE url=?", (url,)
                ).fetchone()
                if row:
                    entry = json.loads(row[0])
                    name = object_name(entry)
                    if name:
                        if (
                            checked_image(shared_directory / name, entry["sha256"])
                            is not None
                        ):
                            reusable[url] = entry

    def collect(url):
        if url in reusable:
            return url, reusable[url]
        entry = old.get(url)
        if (
            isinstance(entry, dict)
            and entry.get("status") == "unavailable"
            and type(entry.get("retry_after")) in (int, float)
            and time.time() < entry["retry_after"] <= time.time() + 3600
        ):
            return url, entry
        name = object_name(entry)
        if name:
            data = checked_image(directory / name, name[:64])
            if data is not None:
                if shared_directory:
                    store_image(shared_directory, name, data)
                return url, entry
        deadline = min(time.monotonic() + 18, budget)
        host = urlsplit(url).hostname
        hint_error = None
        try:
            if deadline <= time.monotonic():
                raise BudgetExhausted("Article preview budget exhausted")
            if direct:
                with lock:
                    if host in refusing:
                        raise _HostRefused(refusing[host])
                return url, preview(url, url, "Cover art", deadline)
            hint_url = (hints or {}).get(url)
            if hint_url:
                try:
                    return url, {
                        **preview(url, hint_url, "Publisher article preview", deadline),
                        "image_source": "feed",
                    }
                except BudgetExhausted:
                    raise
                except Exception as err:
                    # Hint CDN failure must not mark the article host as refusing; fall back to HTML,
                    # but keep its classification so a transient hint timeout is not masked by a 403.
                    hint_error = err
            if deadline <= time.monotonic():
                raise BudgetExhausted("Article preview budget exhausted")
            with lock:
                if host in refusing:
                    raise _HostRefused(refusing[host])
            try:
                page, content_type, final_url = fetch_public(url, 3_000_000, deadline)
            except Exception as error:
                if refused(error):
                    backoff = (
                        _TRANSIENT_BACKOFF_SECS
                        if isinstance(error, TimeoutError)
                        else _DETERMINISTIC_BACKOFF_SECS
                    )
                    with lock:
                        refusing[host] = backoff
                raise
            if "text/html" not in content_type.lower():
                raise ValueError("Article response is not HTML")
            metadata = PreviewMetadata()
            metadata.feed(page_text(page, content_type))
            if not metadata.image:
                raise ValueError("No publisher preview image")
            return url, preview(
                url, urljoin(final_url, metadata.image), metadata.alt, deadline
            )
        except Exception as error:
            backoff = _failure_backoff_seconds(error)
            if hint_error is not None:
                hint_backoff = _failure_backoff_seconds(hint_error)
                if hint_backoff is None:
                    backoff = None
                elif backoff is not None:
                    backoff = min(backoff, hint_backoff)
            return url, {
                "status": "unavailable",
                "reason": str(error)[:180],
                "retry_after": 0 if backoff is None else time.time() + backoff,
            }

    def preview(url, image_url, alt, deadline):
        payload, image_type, image_url = fetch_public(
            image_url, 6_000_000, deadline, IMAGE_ACCEPT
        )
        if not image_type.strip().lower().startswith("image/"):
            raise ValueError("Preview response is not an image")
        with Image.open(io.BytesIO(payload)) as image:
            if image.width * image.height > 20_000_000:
                raise ValueError("Preview dimensions too large")
            image.seek(0)
            image = ImageOps.exif_transpose(image).convert("RGB")
            image.thumbnail((640, 480))
            width, height = image.size
            output = io.BytesIO()
            image.save(output, format="WEBP", quality=84)
        data = output.getvalue()
        digest = hashlib.sha256(data).hexdigest()
        name = digest + ".webp"
        store_image(shared_directory or directory, name, data)
        return {
            "status": "cached",
            "file": name,
            "sha256": digest,
            "width": width,
            "height": height,
            "image_url": image_url,
            "article_url": url,
            "alt": alt,
        }

    lock, refusing = threading.Lock(), {}

    with ThreadPoolExecutor(max_workers=4) as pool:
        entries = dict(pool.map(collect, urls))
    if shared_directory:
        with closing(shared_catalog(shared_directory)) as catalog, catalog:
            for url, entry in entries.items():
                if entry.get("status") == "cached":
                    catalog.execute(
                        "INSERT OR REPLACE INTO previews VALUES (?,?)",
                        (
                            url,
                            json.dumps(
                                entry, ensure_ascii=False, separators=(",", ":")
                            ),
                        ),
                    )
    now = time.time()
    merged = {
        url: entry
        for url, entry in {**old, **entries}.items()
        if not (
            isinstance(entry, dict)
            and entry.get("status") == "unavailable"
            and (
                type(entry.get("retry_after")) not in (int, float)
                or entry["retry_after"] <= now
            )
        )
    }
    manifest = json.dumps(merged, ensure_ascii=False, separators=(",", ":")) + "\n"
    if len(manifest.encode()) > 100_000:
        raise ValueError("Preview manifest exceeds its limit; preserve it")
    atomic_text(manifest_path, manifest)
    return entries


def _webp_dimensions(data):
    """Parse (width, height) directly from a RIFF WEBP header without Pillow.

    Returns None for unrecognized or malformed chunks so callers fall back to Pillow.
    """
    if len(data) < 25 or data[:4] != b"RIFF" or data[8:12] != b"WEBP":
        return None
    chunk = data[12:16]
    if chunk == b"VP8 ":
        if len(data) < 30 or (data[20] & 1) != 0 or data[23:26] != b"\x9d\x01\x2a":
            return None
        width = int.from_bytes(data[26:28], "little") & 0x3FFF
        height = int.from_bytes(data[28:30], "little") & 0x3FFF
        return (width, height) if width > 0 and height > 0 else None
    if chunk == b"VP8L":
        if len(data) < 25 or data[20] != 0x2F:
            return None
        bits = int.from_bytes(data[21:25], "little")
        width = (bits & 0x3FFF) + 1
        height = ((bits >> 14) & 0x3FFF) + 1
        return (width, height) if width > 0 and height > 0 else None
    if chunk == b"VP8X":
        if len(data) < 30:
            return None
        width = int.from_bytes(data[24:27], "little") + 1
        height = int.from_bytes(data[27:30], "little") + 1
        return (width, height) if width > 0 and height > 0 else None
    return None


def cached_previews(directory, urls, responsive=False):
    """Read only checked raster assets for the selected briefing's citations."""
    path = directory / "manifest.json"
    if (
        not path.is_file()
        or path.is_symlink()
        or directory.is_symlink()
        or path.stat().st_size > 100_000
    ):
        return {}, {}
    try:
        entries = json.loads(path.read_text())
    except (ValueError, UnicodeError):
        return {}, {}
    if not isinstance(entries, dict):
        return {}, {}
    selected, files = {}, {}
    verified_data = {}
    verified_dims = {}
    for url in urls:
        entry = entries.get(url, {})
        name = object_name(entry)
        if not name:
            continue
        if name in verified_data:
            data = verified_data[name]
        else:
            asset = directory / name
            if not asset.exists():
                asset = directory.parent / "objects" / name
            data = checked_image(asset, entry.get("sha256"))
            verified_data[name] = data
        if data is None:
            continue
        alt = entry.get("alt")
        selected[url] = {
            **entry,
            "src": "media/" + name,
            "alt": alt if isinstance(alt, str) else "Publisher article preview",
        }
        if responsive:
            dims = verified_dims.get(name, ...)
            if dims is ...:
                parsed = _webp_dimensions(data)
                if parsed is not None:
                    w, h = parsed
                    dims = (w, h) if (0 < w <= 640 and 0 < h <= 480) else None
                    verified_dims[name] = dims
                else:
                    try:
                        from PIL import Image

                        with Image.open(io.BytesIO(data)) as image:
                            if (
                                image.format != "WEBP"
                                or not 0 < image.width <= 640
                                or not 0 < image.height <= 480
                            ):
                                dims = None
                            else:
                                dims = (image.width, image.height)
                    except ImportError:
                        dims = False  # Optional Pillow absent: keep the existing full-size preview.
                    except (ValueError, OSError, Image.DecompressionBombError):
                        dims = None
                    verified_dims[name] = dims
            if dims is None:
                selected.pop(url)
                continue
            if dims is not False:
                width, height = dims
                selected[url].update(
                    width=width,
                    height=height,
                    small_width=thumbnail_dimensions(width, height)[0],
                    small_src="/media/thumb-v1/" + name,
                )
        files["media/" + name] = data
    return selected, files
