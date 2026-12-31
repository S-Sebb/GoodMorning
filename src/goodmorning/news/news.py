#!/usr/bin/env python3
"""Fetch daily news for GoodMorning /gm.

Default: concurrent RSS + Hacker News, cached for one hour and archived
locally. GDELT is opt-in, not on the daily critical path.
Headlines are source wording, not verified neutral summaries. Outlet count
does not prove independent reporting. No article bodies or LLM calls.

Usage:
    python3 scripts/goodmorning.py news --since 2026-10-08 --until 2026-10-08
    python3 scripts/goodmorning.py news --since 2026-10-02 --until 2026-10-08 --format json
    python3 scripts/goodmorning.py news --provider rss --max-items 5 --since 2026-10-08

Date rules:
    - Defaults: yesterday in --timezone (UTC by default).
    - Max 7-day window enforced: (until - since).days must be <= 6.
    - Dates must not be in the future.

Config (env only, never hard-code keys):
    - NEWS_API_KEY: only needed with --provider newsapi (optional fallback).
    - GM_CACHE_DIR: response/headline cache (default: .cache/goodmorning).
    - HTTP_USER_AGENT: optional override for request User-Agent.
"""

import argparse
import datetime as dt
import email.utils
import hashlib
import html
import json
import os
import re
import sqlite3
import stat
import sys
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET
from concurrent.futures import ThreadPoolExecutor
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

from goodmorning.runtime_files import cache_path

from . import news_life
from .news_cache import MAX_BYTES, Fetcher, NewsCache, SourceUnavailable
from .news_rank import AI_PATTERN, POLICY, rank_stories, source_genre
from .news_views import SECTIONS, report_view

MAX_WINDOW_DAYS = 7
DEFAULT_MAX_ITEMS = 4
MAX_EXCLUDE_FILE_BYTES = 1024 * 1024
MAX_EXCLUDE_URLS = 5000
HN_MIN_POINTS = 50
TIMEOUT = 8
UA = os.environ.get("HTTP_USER_AGENT", "GoodMorning-news/2.0")
SOURCES_FILE = os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "news_sources.json"
)
HN_API = "https://hn.algolia.com/api/v1/search"
GDELT_API = "https://api.gdeltproject.org/api/v2/doc/doc"

STOPWORDS = frozenset(
    [
        "the",
        "a",
        "an",
        "in",
        "on",
        "of",
        "to",
        "for",
        "and",
        "or",
        "as",
        "at",
        "by",
        "with",
        "from",
        "after",
        "amid",
        "over",
        "under",
        "says",
        "say",
        "said",
        "new",
        "says",
        "us",
        "uk",
        "live",
        "updates",
        "update",
        "report",
        "reports",
        "amid",
    ]
)
# Only real tags: a literal "x < y and z > w" in a headline is text, not markup.
TAG = re.compile(r"</?[A-Za-z][^<>]*>")
CJK = re.compile(r"[\u3400-\u9fff\uf900-\ufaff]+")
WORD_RE = re.compile(r"[a-z0-9]+")
NUMBER_RE = re.compile(r"\b\d+(?:\.\d+)?\b")
NEGATED_RE = re.compile(r"\b(?:not|no|never|denies|denied)\b", re.IGNORECASE)
MEDIA_NS = ("{http://search.yahoo.com/mrss/}", "{http://www.rssboard.org/media-rss}")
CONTENT_ENCODED = "{http://purl.org/rss/1.0/modules/content/}encoded"
IMG_SRC = re.compile(
    r"""<img\b[^>]*?\bsrc\s*=\s*["']([^"']+)["'][^>]*>""", re.IGNORECASE
)


def parse_args(argv=None):
    p = argparse.ArgumentParser(description="Fetch AI + major news for a date range.")
    p.add_argument(
        "--since",
        default=None,
        help="Start date YYYY-MM-DD (default: yesterday locally)",
    )
    p.add_argument(
        "--until", default=None, help="End date YYYY-MM-DD (default: same as --since)"
    )
    p.add_argument(
        "--provider",
        default="all",
        choices=["all", "rss", "hn", "gdelt", "newsapi"],
        help="'all' = RSS + HN; GDELT is opt-in for historical discovery.",
    )
    p.add_argument(
        "--format",
        default="markdown",
        choices=["markdown", "json"],
        help="Output format (default: markdown).",
    )
    p.add_argument(
        "--max-items",
        type=int,
        default=DEFAULT_MAX_ITEMS,
        help=f"Max stories per section per day (default: {DEFAULT_MAX_ITEMS}).",
    )
    p.add_argument("--timeout", type=int, default=TIMEOUT, help="HTTP timeout seconds.")
    p.add_argument(
        "--cache-dir",
        default=str(cache_path()),
        help="Local response cache and headline archive directory.",
    )
    p.add_argument(
        "--no-cache",
        action="store_true",
        help="Use memory only; no persistent reads/writes.",
    )
    p.add_argument(
        "--offline",
        action="store_true",
        help="Read local archive/cache without network access.",
    )
    p.add_argument(
        "--refresh",
        action="store_true",
        help="Revalidate responses before the one-hour TTL.",
    )
    p.add_argument("--timezone", default="UTC", help="IANA timezone (default: UTC).")
    p.add_argument(
        "--country",
        help="Country ISO code, confirmed during initialization; adds national news.",
    )
    p.add_argument(
        "--city",
        default=None,
        help="Saved user city/location; adds local resident-impacting Life news.",
    )
    p.add_argument(
        "--region",
        default="",
        help="Saved user region ('global' or 'mainland-china') for Life news.",
    )
    p.add_argument(
        "--sources",
        default=SOURCES_FILE,
        help="Feed config; country feeds can be user-local.",
    )
    p.add_argument(
        "--max-links",
        type=int,
        default=1,
        choices=[1, 2],
        help="Links per story (default: 1).",
    )
    p.add_argument(
        "--details", action="store_true", help="Include full source metadata in JSON."
    )
    p.add_argument(
        "--view",
        choices=("full", "stories", "candidates", "sections"),
        default="full",
        help="--latest JSON projection; stories omits candidate/diagnostic history; "
        "sections lists picks and top candidates for every section at once",
    )
    p.add_argument(
        "--offset",
        type=int,
        default=0,
        help="Candidate page offset for --view candidates",
    )
    p.add_argument("--limit", type=int, default=10, help="Candidate page size, 1..30")
    p.add_argument(
        "--audit",
        action="store_true",
        help="Include up to 30 ranked candidates and source diagnostics; no article fetches.",
    )
    actions = p.add_mutually_exclusive_group()
    actions.add_argument(
        "--latest",
        action="store_true",
        help="The 24 hours before --as-of instead of whole dates.",
    )
    p.add_argument(
        "--as-of",
        help="--latest cutoff: ISO time with UTC offset, not in the future (default: now).",
    )
    actions.add_argument(
        "--verify-sources",
        action="store_true",
        help="Fresh national-feed checks only; JSON counts, nothing saved.",
    )
    p.add_argument(
        "--today", help="Explicit YYYY-MM-DD local date for deterministic tests."
    )
    p.add_argument(
        "--sections",
        default=None,
        help="Comma-separated subset of ai,major,national (default: all).",
    )
    p.add_argument(
        "--exclude-urls-file",
        default=None,
        help="Optional read-only file of newline-separated canonical URLs to exclude before ranking.",
    )
    return p.parse_args(argv)


def parse_sections(raw):
    if raw is None:
        return None
    parts = [part.strip().lower() for part in raw.split(",")]
    if not parts or any(part not in SECTIONS for part in parts):
        sys.exit(
            "error: --sections must be a comma-separated subset of ai,major,national,life"
        )
    return tuple(section for section in SECTIONS if section in parts)


def load_exclude_urls(path):
    """Read newline-separated canonical URLs from a bounded local regular file."""
    if not path:
        return set()
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    try:
        fd = os.open(path, flags)
    except FileNotFoundError:
        return set()
    except OSError as error:
        raise ValueError("exclude-urls-file cannot be opened safely") from error
    try:
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            raise ValueError("exclude-urls-file must be a regular file")
        with os.fdopen(fd, "rb") as f:
            fd = None
            raw = f.read(MAX_EXCLUDE_FILE_BYTES + 1)
    finally:
        if fd is not None:
            os.close(fd)
    if len(raw) > MAX_EXCLUDE_FILE_BYTES:
        raise ValueError("exclude-urls-file exceeds 1 MiB limit")
    urls = set()
    for count, line in enumerate(raw.decode("utf-8").splitlines(), 1):
        if count > MAX_EXCLUDE_URLS:
            raise ValueError("exclude-urls-file exceeds line limit")
        text = line.strip()
        if not text or text.startswith("#"):
            continue
        try:
            url = canonical_url(text)
        except ValueError:
            continue
        if url:
            urls.add(url)
    return urls


def context_key(timezone, country, sources):
    """Stable archive scope for an effective feed configuration."""
    effective = {
        "feeds": sources["feeds"],
        "national": sources.get("countries", {}).get(country, []),
        "domain_lean": sources.get("domain_lean", {}),
    }
    effective["ranking_policy"] = POLICY
    if sources.get("editorial_review"):
        effective["editorial_review"] = True
    encoded = json.dumps(
        [timezone, country, effective],
        ensure_ascii=False,
        sort_keys=True,
        separators=(",", ":"),
    )
    return hashlib.sha256(encoded.encode()).hexdigest()


def parse_day(s, name):
    try:
        day = dt.date.fromisoformat(s)
        if day.isoformat() != s:
            raise ValueError
        return day
    except ValueError:
        sys.exit(f"error: --{name} must be YYYY-MM-DD, got '{s}'")


def load_sources(path=SOURCES_FILE):
    with open(path, encoding="utf-8") as f:
        cfg = json.load(f)
    if not isinstance(cfg, dict) or not isinstance(cfg.get("feeds"), list):
        raise ValueError("feed config needs a feeds list")
    countries = cfg.get("countries", {})
    if not isinstance(countries, dict) or not all(
        isinstance(v, list) for v in countries.values()
    ):
        raise ValueError("countries must map ISO codes to feed lists")
    for feed in cfg["feeds"] + [f for feeds in countries.values() for f in feeds]:
        if (
            not isinstance(feed, dict)
            or not isinstance(feed.get("name"), str)
            or not isinstance(feed.get("url"), str)
            or not canonical_url(feed["url"])
            or feed.get("section") not in ("ai", "major", "national", "life")
        ):
            raise ValueError("invalid feed entry")
    if not isinstance(cfg.get("domain_lean", {}), dict):
        raise ValueError("domain_lean must be a mapping")
    if cfg.get("ranking_policy", POLICY) != POLICY:
        raise ValueError("unsupported ranking policy")
    if type(cfg.get("editorial_review", False)) is not bool:
        raise ValueError("editorial_review must be a boolean")
    for feed in cfg["feeds"] + [feed for feeds in countries.values() for feed in feeds]:
        if (
            feed.get("role", "journalism") not in ("journalism", "primary", "discovery")
            or type(feed.get("priority", 0)) is not int
            or not 0 <= feed.get("priority", 0) <= 3
            or type(feed.get("ai_topic", False)) is not bool
        ):
            raise ValueError("invalid feed selection metadata")
    return cfg


def domain_of(url):
    try:
        return (urllib.parse.urlparse(url).hostname or "").lower().removeprefix("www.")
    except ValueError:
        return ""


def http_get(url, timeout, headers=None):
    req = urllib.request.Request(url, headers={"User-Agent": UA, **(headers or {})})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        body = r.read(MAX_BYTES + 1)
    if len(body) > MAX_BYTES:
        raise ValueError("response exceeds 4 MiB limit")
    return body


def rss_pubdate(text):
    try:
        return email.utils.parsedate_to_datetime(text)
    except (TypeError, ValueError, OverflowError):
        return None


def iso_pubdate(text):
    try:
        return dt.datetime.fromisoformat(text.strip().replace("Z", "+00:00"))
    except (ValueError, AttributeError):
        return None


def plain_text(text, limit):
    # Strip markup before unescaping so escaped "<" stays text; a second pass
    # removes markup that a feed escaped twice.
    text = html.unescape(TAG.sub(" ", text or ""))
    return re.sub(r"\s+", " ", TAG.sub(" ", text)).strip()[:limit]


def clean_title(text):
    return plain_text(text, 240)


def canonical_url(url):
    parts = urllib.parse.urlsplit(url.strip())
    if (
        parts.scheme not in ("http", "https")
        or not parts.hostname
        or parts.username
        or parts.password
    ):
        return ""
    # Drop tracking parameters but keep every other parameter byte for byte.
    query = "&".join(
        part
        for part in parts.query.split("&")
        if part
        and not (
            (key := part.split("=", 1)[0].lower()).startswith(("utm_", "at_"))
            or key in ("fbclid", "gclid", "ocid")
        )
    )
    return urllib.parse.urlunsplit(
        (parts.scheme.lower(), parts.netloc.lower(), parts.path, query, "")
    )


_NON_IMAGE_MEDIA_EXTS = (
    ".mp4",
    ".m3u8",
    ".mp3",
    ".wav",
    ".mov",
    ".webm",
    ".m4v",
    ".m4a",
    ".ogg",
    ".oga",
    ".ogv",
    ".avi",
    ".mkv",
    ".flv",
    ".pdf",
)


def _parse_dimension(raw):
    text = (raw or "").strip().lower()
    if text.endswith("px"):
        text = text[:-2].strip()
    if text.isascii() and text.isdigit() and len(text) <= 6:
        return int(text)
    return None


def _is_tiny_media_element(elem):
    for attr in ("width", "height"):
        dim = _parse_dimension(elem.get(attr))
        if dim is not None and dim <= 2:
            return True
    return False


def _media_content_is_image(elem, url):
    medium = (elem.get("medium") or "").strip().lower()
    mime = (elem.get("type") or "").strip().lower()
    if medium and medium != "image":
        return False
    if mime:
        return mime.startswith("image/")
    if medium == "image":
        return True
    try:
        path = urllib.parse.urlsplit(url).path.lower()
    except ValueError:
        return False
    return not path.endswith(_NON_IMAGE_MEDIA_EXTS)


def _extract_img_tags(markup_text):
    from html.parser import HTMLParser

    class _ImgTagParser(HTMLParser):
        def __init__(self):
            super().__init__()
            self.images = []

        def handle_starttag(self, tag, attrs):
            if tag != "img":
                return
            values = {name.lower(): (val or "") for name, val in attrs}
            src = values.get("src", "").strip()
            if src:
                self.images.append((src, values.get("width"), values.get("height")))

    raw = markup_text or ""
    parser = _ImgTagParser()
    parser.feed(raw)
    if not parser.images and "&lt;" in raw.lower():
        parser = _ImgTagParser()
        parser.feed(html.unescape(raw))
    return parser.images


def feed_image(item, *markup):
    """Publisher image named in the feed itself: a fallback when the article page
    hides its preview metadata or refuses automated requests."""
    candidates = []

    def add(raw_url, width, priority):
        image = (raw_url or "").strip()
        image = "https:" + image if image.startswith("//") else image
        if not (image.startswith("https://") and len(image) <= 2000):
            return
        w = width if (width is not None and width > 0) else None
        candidates.append((image, w, priority, len(candidates)))

    for ns in MEDIA_NS:
        for e in item.iter(ns + "content"):
            raw_url = (e.get("url") or "").strip()
            if (
                raw_url
                and not _is_tiny_media_element(e)
                and _media_content_is_image(e, raw_url)
            ):
                add(raw_url, _parse_dimension(e.get("width")), 0)
    for e in item.iter("enclosure"):
        if (e.get("type") or "").strip().lower().startswith(
            "image/"
        ) and not _is_tiny_media_element(e):
            add(e.get("url"), _parse_dimension(e.get("width")), 1)
    for e in item.iter("{http://www.w3.org/2005/Atom}link"):
        if (
            e.get("rel") == "enclosure"
            and (e.get("type") or "").strip().lower().startswith("image/")
            and not _is_tiny_media_element(e)
        ):
            add(e.get("href"), _parse_dimension(e.get("width")), 2)
    for ns in MEDIA_NS:
        for e in item.iter(ns + "thumbnail"):
            if not _is_tiny_media_element(e):
                add(e.get("url"), _parse_dimension(e.get("width")), 3)
    for text in markup:
        for src, width_attr, height_attr in _extract_img_tags(text):
            w = _parse_dimension(width_attr)
            h = _parse_dimension(height_attr)
            # Skip tracking pixels and spacers, which some feeds embed in every item.
            if (
                (w is not None and w <= 2)
                or (h is not None and h <= 2)
                or re.search(r"pixel|tracking|spacer|beacon", src, re.IGNORECASE)
            ):
                continue
            add(src, w, 4)

    if not candidates:
        return None
    best = min(
        candidates,
        key=lambda c: (
            0 if (c[1] is not None and c[1] >= 400) else (1 if c[1] is None else 2),
            -(c[1] or 0),
            c[2],
            c[3],
        ),
    )
    return best[0]


def fetch_rss(url, timeout, fetch=http_get):
    data = fetch(url, timeout)
    root = ET.fromstring(data)
    items = []
    for item in root.iter():
        if item.tag not in ("item", "{http://purl.org/rss/1.0/}item"):
            continue
        ns = "{http://purl.org/rss/1.0/}" if item.tag.startswith("{") else ""
        title = clean_title(item.findtext(ns + "title") or "")
        link = (item.findtext(ns + "link") or "").strip()
        pub = rss_pubdate((item.findtext("pubDate") or "").strip())
        pub = pub or iso_pubdate(
            item.findtext("{http://purl.org/dc/elements/1.1/}date")
        )
        if title and link:
            description = item.findtext(ns + "description") or ""
            items.append(
                {
                    "title": title,
                    "url": link,
                    "published": pub,
                    "summary": plain_text(description, 600),
                }
            )
            image = feed_image(item, description, item.findtext(CONTENT_ENCODED))
            if image:
                items[-1]["image"] = image
    for entry in root.iter("{http://www.w3.org/2005/Atom}entry"):
        title_el = entry.find("{http://www.w3.org/2005/Atom}title")
        link_el = next(
            (
                e
                for e in entry.findall("{http://www.w3.org/2005/Atom}link")
                if e.get("rel", "alternate") == "alternate"
            ),
            None,
        )
        pub_el = entry.find("{http://www.w3.org/2005/Atom}published")
        date_basis = "published"
        if pub_el is None:
            pub_el = entry.find("{http://www.w3.org/2005/Atom}updated")
            date_basis = "updated"
        title = (
            clean_title("".join(title_el.itertext())) if title_el is not None else ""
        )
        link = link_el.get("href", "").strip() if link_el is not None else ""
        pub = None
        if pub_el is not None and pub_el.text:
            try:
                pub = dt.datetime.fromisoformat(
                    pub_el.text.strip().replace("Z", "+00:00")
                )
            except ValueError:
                pub = None
        if title and link:
            description = entry.findtext("{http://www.w3.org/2005/Atom}summary") or ""
            items.append(
                {
                    "title": title,
                    "url": link,
                    "published": pub,
                    "date_basis": date_basis,
                    "summary": plain_text(description, 600),
                }
            )
            image = feed_image(
                entry,
                description,
                entry.findtext("{http://www.w3.org/2005/Atom}content"),
            )
            if image:
                items[-1]["image"] = image
    if root.tag not in (
        "rss",
        "{http://www.w3.org/1999/02/22-rdf-syntax-ns#}RDF",
        "{http://www.w3.org/2005/Atom}feed",
    ):
        raise ValueError("unrecognized feed format")
    return items[:200]


def fetch_hn(
    since, until, timeout, max_items=100, fetch=http_get, min_points=HN_MIN_POINTS
):
    start_ts = int(dt.datetime.combine(since, dt.time.min, tzinfo=dt.UTC).timestamp())
    end_ts = int(
        dt.datetime.combine(
            until + dt.timedelta(days=1), dt.time.min, tzinfo=dt.UTC
        ).timestamp()
    )
    filters = f"created_at_i>={start_ts},created_at_i<{end_ts}"
    if min_points > 0:
        filters += f",points>={min_points}"
    params = urllib.parse.urlencode(
        {
            # Broad date-bounded discovery also finds releases named without 'AI'.
            "query": "",
            "tags": "story",
            "numericFilters": filters,
            "hitsPerPage": max_items,
        }
    )
    d = json.loads(fetch(f"{HN_API}?{params}", timeout))
    out = []
    for h in d.get("hits", []):
        title = h.get("title") or ""
        url = (
            h.get("url") or f"https://news.ycombinator.com/item?id={h.get('objectID')}"
        )
        ts = h.get("created_at_i")
        pub = dt.datetime.fromtimestamp(ts, tz=dt.UTC) if ts else None
        if title:
            points = h.get("points")
            out.append(
                {
                    "title": title.strip(),
                    "url": url,
                    "published": pub,
                    "date_basis": "submitted",
                    "points": min(max(points, 0), 100000) if type(points) is int else 0,
                    "role": "discovery",
                }
            )
    return out


def fetch_gdelt(query, since, until, timeout, maxrecords=100, fetch=http_get):
    params = urllib.parse.urlencode(
        {
            "query": f"{query} sourcelang:english",
            "mode": "artlist",
            "maxrecords": maxrecords,
            "format": "json",
            "startdatetime": since.strftime("%Y%m%d%H%M%S"),
            "enddatetime": (until + dt.timedelta(days=1)).strftime("%Y%m%d%H%M%S"),
        }
    )
    url = f"{GDELT_API}?{params}"
    raw = json.loads(fetch(url, timeout))
    if not isinstance(raw, dict) or "articles" not in raw:
        raise ValueError("invalid GDELT response")
    out = []
    for a in raw.get("articles", []) if isinstance(raw, dict) else []:
        title = (a.get("title") or "").strip()
        link = (a.get("url") or "").strip()
        pub = None
        seen = (a.get("seendate") or "").strip()  # YYYYMMDDTHHMMSSZ
        try:
            pub = dt.datetime.strptime(seen, "%Y%m%dT%H%M%SZ").replace(tzinfo=dt.UTC)
        except ValueError:
            pub = None
        if title and link:
            out.append(
                {
                    "title": title,
                    "url": link,
                    "published": pub,
                    "date_basis": "first_seen",
                    "domain": (a.get("domain") or domain_of(link)),
                }
            )
    return out


def fetch_newsapi(since, until, timeout, fetch=http_get):
    key = os.environ.get("NEWS_API_KEY", "")
    if not key:
        sys.exit(
            "error: --provider newsapi needs NEWS_API_KEY env var. "
            "Get one at https://newsapi.org, export NEWS_API_KEY=<key>, retry."
        )
    params = urllib.parse.urlencode(
        {
            "q": "artificial intelligence",
            "from": since.isoformat(),
            "to": (until + dt.timedelta(days=1)).isoformat(),
            "language": "en",
            "sortBy": "publishedAt",
            "pageSize": 50,
        }
    )
    d = json.loads(
        fetch(
            f"https://newsapi.org/v2/everything?{params}",
            timeout,
            headers={"X-Api-Key": key},
        )
    )
    if d.get("status") != "ok":
        raise ValueError("NewsAPI request failed")
    out = []
    for a in d.get("articles", []):
        pub = None
        try:
            pub = dt.datetime.fromisoformat(
                a.get("publishedAt", "").replace("Z", "+00:00")
            )
        except ValueError:
            pass
        out.append(
            {
                "title": (a.get("title") or "").strip(),
                "url": (a.get("url") or "").strip(),
                "published": pub,
            }
        )
    return out


def bucket(items, source, section, lean, since, until, timezone=dt.UTC):
    dated = []
    for it in items:
        pub = it["published"]
        if isinstance(pub, str):  # cache round-trip stores ISO strings
            try:
                pub = dt.datetime.fromisoformat(pub)
            except ValueError:
                pub = None
        if pub is None or pub.tzinfo is None:
            continue  # Never invent a date or timezone for backfill.
        day = pub.astimezone(timezone).date()
        title = clean_title(it["title"])
        try:
            url = canonical_url(it["url"])
        except ValueError:
            continue
        if not title or not url or not (since <= day <= until):
            continue
        dated.append(
            {
                "date": day.isoformat(),
                "title": title,
                "source": it.get("publisher") or source,
                "url": url,
                "lean": lean,
                "date_basis": it.get("date_basis", "published"),
                "published": pub.astimezone(dt.UTC).isoformat(),
                "section": section,
            }
        )
        for key in ("summary", "role", "priority", "points", "image"):
            if key in it:
                dated[-1][key] = it[key]
    return dated


def title_words(title):
    words = {
        w for w in WORD_RE.findall(title.lower()) if len(w) > 2 and w not in STOPWORDS
    }
    # Chinese has no spaces between words; character pairs approximate them.
    return words | {
        run[i : i + 2] for run in CJK.findall(title) for i in range(len(run) - 1)
    }


def is_ai(title):
    return bool(AI_PATTERN.search(title))


QUIET_DAY_FLOOR = 2


def period(item):
    """Dated reports group and limit stories per day; a rolling window is one period."""
    return item.get("period", item["date"])


def select_stories(stories, max_items):
    """Same period/section limit for both renderers; favor breadth over repeated outlets."""
    selected, counts, outlet_counts = [], {}, {}
    ordered = rank_stories(stories)
    deferred = []
    # Pass 1: select eligible non-life stories.
    selected_non_life_urls = set()
    for story in ordered:
        if story["section"] == "life":
            continue
        if story.get("ranking", {}).get("eligible") is False:
            continue
        key = (period(story), story["section"])
        if counts.get(key, 0) >= max_items:
            continue
        domain = domain_of(story["sources"][0]["url"])
        outlet_key = (*key, domain)
        if story["outlets"] == 1 and outlet_counts.get(outlet_key, 0) >= 2:
            deferred.append(story)
            continue
        selected.append(story)
        counts[key] = counts.get(key, 0) + 1
        outlet_counts[outlet_key] = outlet_counts.get(outlet_key, 0) + 1
        selected_non_life_urls.update(
            news_life.dedupe_url(src["url"]) for src in story["sources"]
        )
    for story in deferred:
        key = period(story), story["section"]
        if counts.get(key, 0) < max_items:
            selected.append(story)
            counts[key] = counts.get(key, 0) + 1
            selected_non_life_urls.update(
                news_life.dedupe_url(src["url"]) for src in story["sources"]
            )
    # Pass 2: quiet-day floor backfill for non-life sections BEFORE selecting life,
    # so backfilled non-life URLs are also excluded from life.
    # Life is excluded so quiet days in smaller cities cleanly yield 0 stories instead of filler.
    quiet_excluded = {
        "isolated_incident_or_human_interest",
        "entertainment_or_personal_story",
        "promotion",
        "customer_marketing",
        "roundup_not_a_specific_development",
        "self_promoted_project",
    }
    for story in ordered:
        ranking = story["ranking"]
        key = period(story), story["section"]
        if (
            story["section"] != "life"
            and counts.get(key, 0) < min(QUIET_DAY_FLOOR, max_items)
            and not ranking["eligible"]
            and ranking["score"] >= 0
            and ranking["genre"] == "news"
            and ranking.get("ai_relevant", True)
            and not quiet_excluded.intersection(ranking["reasons"])
        ):
            ranking["reasons"] = ranking["reasons"] + ["best_available_on_quiet_day"]
            selected.append(story)
            counts[key] = counts.get(key, 0) + 1
            selected_non_life_urls.update(
                news_life.dedupe_url(src["url"]) for src in story["sources"]
            )
    # Pass 3: select eligible life stories, excluding any URL already selected in non-life sections.
    life_deferred = []
    for story in ordered:
        if story["section"] != "life":
            continue
        if story.get("ranking", {}).get("eligible") is False:
            continue
        if any(
            news_life.dedupe_url(src["url"]) in selected_non_life_urls
            for src in story["sources"]
        ):
            continue
        key = (period(story), story["section"])
        if counts.get(key, 0) >= max_items:
            continue
        domain = domain_of(story["sources"][0]["url"])
        outlet_key = (*key, domain)
        if story["outlets"] == 1 and outlet_counts.get(outlet_key, 0) >= 2:
            life_deferred.append(story)
            continue
        selected.append(story)
        counts[key] = counts.get(key, 0) + 1
        outlet_counts[outlet_key] = outlet_counts.get(outlet_key, 0) + 1
    for story in life_deferred:
        if any(
            news_life.dedupe_url(src["url"]) in selected_non_life_urls
            for src in story["sources"]
        ):
            continue
        key = period(story), story["section"]
        if counts.get(key, 0) < max_items:
            selected.append(story)
            counts[key] = counts.get(key, 0) + 1
    positions = {id(story): index for index, story in enumerate(ordered)}
    selected.sort(key=lambda story: positions[id(story)])
    return selected


def compact_story(story, max_links):
    result = {
        "date": story["date"],
        "section": story["section"],
        "title": story["title"],
        "outlets": story["outlets"],
        "links": [
            {"source": s["source"], "url": s["url"]}
            for s in story["sources"][:max_links]
        ],
    }
    if story.get("date_basis", "published") != "published":
        result["date_basis"] = story["date_basis"]
    if story.get("ranking"):
        result["ranking"] = story["ranking"]
        if story["sources"][0].get("summary"):
            result["summary"] = story["sources"][0]["summary"][:280]
        for link, source in zip(result["links"], story["sources"]):
            link["role"] = source.get("role", "unknown")
    return result


def coverage_for(stories, since, until, country=None, sections=None, city=None):
    coverage = {}
    day = since
    active = (
        list(sections)
        if sections is not None
        else ["ai", "major"]
        + (["national"] if country else [])
        + (["life"] if city else [])
    )
    while day <= until:
        ds = day.isoformat()
        coverage[ds] = {
            section: sum(s["date"] == ds and s["section"] == section for s in stories)
            for section in active
        }
        day += dt.timedelta(days=1)
    return coverage


_CONFLICT_PAIRS = (
    (
        frozenset(
            {"fail", "fails", "failed", "failure", "collapse", "collapses", "collapsed"}
        ),
        frozenset(
            {
                "succeed",
                "succeeds",
                "succeeded",
                "success",
                "pass",
                "passes",
                "passed",
                "agree",
                "agrees",
                "agreed",
            }
        ),
    ),
    (frozenset({"man", "men"}), frozenset({"woman", "women"})),
    (frozenset({"male", "males"}), frozenset({"female", "females"})),
    (frozenset({"boy", "boys"}), frozenset({"girl", "girls"})),
    (
        frozenset({"rise", "rises", "rose", "surge", "surges", "surged"}),
        frozenset(
            {
                "fall",
                "falls",
                "fell",
                "drop",
                "drops",
                "dropped",
                "plunge",
                "plunges",
                "plunged",
            }
        ),
    ),
    (
        frozenset({"gain", "gains", "gained", "win", "wins", "won"}),
        frozenset({"lose", "loses", "lost"}),
    ),
    (
        frozenset(
            {
                "reject",
                "rejects",
                "rejected",
                "block",
                "blocks",
                "blocked",
                "ban",
                "bans",
                "banned",
            }
        ),
        frozenset(
            {
                "approve",
                "approves",
                "approved",
                "accept",
                "accepts",
                "accepted",
                "allow",
                "allows",
                "allowed",
            }
        ),
    ),
    (
        frozenset({"arrest", "arrests", "arrested"}),
        frozenset(
            {
                "release",
                "releases",
                "released",
                "free",
                "frees",
                "freed",
                "acquit",
                "acquits",
                "acquitted",
            }
        ),
    ),
    (frozenset({"open", "opens", "opened"}), frozenset({"close", "closes", "closed"})),
)


def _has_conflicting_terms(only_a, only_b):
    for left, right in _CONFLICT_PAIRS:
        if (only_a & left and only_b & right) or (only_a & right and only_b & left):
            return True
    return False


def _matches_meta(a, b):
    # a, b are (url, casefolded, words, numbers, negated) within the same (period, section) partition.
    if a[0] == b[0] or a[1] == b[1]:
        return True
    if a[3] and b[3] and a[3] != b[3]:
        return False
    if a[4] != b[4]:
        return False
    words, other = a[2], b[2]
    if not words or not other:
        return False
    common = len(words & other)
    if common < 4:
        return False
    only_a, only_b = words - other, other - words
    if _has_conflicting_terms(only_a, only_b):
        return False
    if len(only_a) == 1 and len(only_b) == 1 and min(len(words), len(other)) <= 5:
        return False
    jaccard = common / (len(words) + len(other) - common)
    overlap = common / min(len(words), len(other))
    return jaccard >= 0.35 or overlap >= 0.5


def group_stories(items, exclude_urls=None):
    """Conservative headline matching; no transitive chains or neutrality claims."""
    groups = {}
    partitions_meta = {}
    indexes = {}
    for item in sorted(
        items, key=lambda i: (i["date"], i["section"], i["url"], i["title"])
    ):
        title = item["title"]
        url = item["url"]
        cf = title.casefold()
        words = title_words(title)
        numbers = frozenset(NUMBER_RE.findall(title))
        negated = bool(NEGATED_RE.search(title))
        meta = (url, cf, words, numbers, negated)

        pkey = (period(item), item["section"])
        partition = groups.setdefault(pkey, [])
        p_meta = partitions_meta.setdefault(pkey, [])
        by_url, by_title, by_word = indexes.setdefault(pkey, ({}, {}, {}))

        candidates = set()
        if url in by_url:
            candidates.update(by_url[url])
        if cf in by_title:
            candidates.update(by_title[cf])
        if len(words) >= 4:
            counts = {}
            for w in words:
                for gid in by_word.get(w, ()):
                    c = counts.get(gid, 0) + 1
                    counts[gid] = c
                    if c == 4:
                        candidates.add(gid)

        matched_gid = None
        if candidates:
            for gid in sorted(candidates):
                if all(_matches_meta(meta, m_meta) for m_meta in p_meta[gid]):
                    matched_gid = gid
                    break
        if matched_gid is None:
            gid = len(partition)
            partition.append([item])
            p_meta.append([meta])
            by_url.setdefault(url, []).append(gid)
            by_title.setdefault(cf, []).append(gid)
            for w in words:
                by_word.setdefault(w, []).append(gid)
        else:
            partition[matched_gid].append(item)
            p_meta[matched_gid].append(meta)
    stories = []
    for members in (g for partition in groups.values() for g in partition):
        if exclude_urls and any(
            canonical_url(m["url"]) in exclude_urls for m in members
        ):
            continue
        members.sort(
            key=lambda m: (
                m.get("via", "rss") != "rss",
                source_genre(m) != "news",
                m.get("role") == "primary",
                m["published"] or "~~~~",
                m["source"],
                m["title"],
            )
        )
        # One link per publisher domain, not per retrieval path.
        seen, uniq = set(), []
        for m in members:
            publisher = domain_of(m["url"])
            if publisher in seen:
                continue
            seen.add(publisher)
            uniq.append(m)
        stories.append(
            {
                "date": uniq[0]["date"],
                "period": period(uniq[0]),
                "section": uniq[0]["section"],
                "title": uniq[0]["title"],
                "time": (uniq[0]["published"] or "")[11:16] or "--:--",
                "date_basis": uniq[0].get("date_basis", "published"),
                "outlets": len(uniq),
                "sources": uniq,
            }
        )
    stories.sort(
        key=lambda s: (
            period(s),
            s["section"],
            -s["outlets"],
            s["sources"][0].get("via", "rss") != "rss",
            -iso_pubdate(s["sources"][0]["published"]).timestamp(),
            s["title"].casefold(),
        )
    )
    return stories


def story_line_md(story, max_links=1):
    title = re.sub(r"([\\`*_{}\[\]<>])", r"\\\1", story["title"])
    links = ", ".join(
        f"[{s['source']}]({s['url'].replace('(', '%28').replace(')', '%29')})"
        for s in story["sources"][:max_links]
    )
    count = "single outlet" if story["outlets"] == 1 else f"{story['outlets']} outlets"
    if story.get("date_basis", "published") != "published":
        count += f"; date {story['date_basis'].replace('_', ' ')}, not publication"
    return f"- {title} — {links}; {count}"


def to_markdown(
    stories,
    since,
    until,
    max_items,
    failures,
    max_links=1,
    country=None,
    sections=None,
    city=None,
):
    lines = [
        f"# News {since.isoformat()} to {until.isoformat()}",
        "_Source headlines; outlet counts do not establish independent confirmation._",
        "",
    ]
    if failures:
        lines.append("_Coverage notes:_")
        for f in failures:
            lines.append(f"- {f}")
        lines.append("")
    day = since
    while day <= until:
        ds = day.isoformat()
        lines.append(f"## {ds}")
        available = [("ai", "AI news"), ("major", "World news")]
        if country:
            available.append(("national", f"National news ({country})"))
        if city:
            available.append(("life", f"Life news ({city})"))
        active = (
            [entry for entry in available if entry[0] in sections]
            if sections is not None
            else available
        )
        for section, heading in active:
            group = [s for s in stories if s["date"] == ds and s["section"] == section][
                :max_items
            ]
            if section == "life" and not group:
                continue
            lines.append(f"### {heading}")
            if not group:
                lines.append("(no dated items collected; coverage may be incomplete)")
            for story in group:
                lines.append(story_line_md(story, max_links))
        lines.append("")
        day += dt.timedelta(days=1)
    return "\n".join(lines).rstrip() + "\n"


def main(argv=None):
    try:
        return run(argv)
    except (OSError, UnicodeError, sqlite3.Error, ValueError, OverflowError):
        # Never print provider text, configuration contents, or credentials.
        print(
            "error: news cache/configuration is unavailable or invalid; preserve files and check configuration",
            file=sys.stderr,
        )
        return 1


def run(argv=None):
    args = parse_args(argv)
    args.cache_dir = str(cache_path(args.cache_dir))
    if not 1 <= args.limit <= 30 or args.offset < 0:
        raise ValueError("invalid news page size/offset")
    if (args.view != "full" or args.offset) and not args.latest:
        raise ValueError("views require --latest")
    try:
        timezone = ZoneInfo(args.timezone)
    except (ZoneInfoNotFoundError, ValueError):
        sys.exit("error: --timezone must be a valid IANA timezone")
    today = (
        parse_day(args.today, "today")
        if args.today
        else dt.datetime.now(timezone).date()
    )
    if args.as_of and not args.latest:
        sys.exit("error: --as-of requires --latest")
    if args.latest:
        if args.since or args.until or args.today:
            sys.exit(
                "error: --latest covers the 24 hours before its cutoff; omit --today and --since/--until"
            )
        try:
            args.as_of = (
                dt.datetime.fromisoformat(args.as_of)
                if args.as_of
                else dt.datetime.now(dt.UTC)
            )
        except ValueError:
            sys.exit("error: --as-of must be an ISO time")
        if args.as_of.tzinfo is None or args.as_of > dt.datetime.now(dt.UTC):
            sys.exit("error: --as-of needs a UTC offset and must not be in the future")
        cutoff = args.as_of.astimezone(timezone)
        args.since, args.until = (
            (cutoff - dt.timedelta(days=1)).date().isoformat(),
            cutoff.date().isoformat(),
        )
    yesterday = today - dt.timedelta(days=1)
    since = parse_day(args.since, "since") if args.since else yesterday
    until = parse_day(args.until, "until") if args.until else since
    if since > until:
        sys.exit(f"error: --since {since} is after --until {until}")
    if (until - since).days > MAX_WINDOW_DAYS - 1:
        sys.exit(
            f"error: max {MAX_WINDOW_DAYS}-day backfill exceeded "
            f"({(until - since).days + 1} days requested)"
        )
    if until > today:
        sys.exit(f"error: --until {until} is in the future")
    if args.max_items < 1:
        sys.exit("error: --max-items must be >= 1")
    if args.timeout < 1:
        sys.exit("error: --timeout must be >= 1")
    if args.offline and (args.no_cache or args.refresh):
        sys.exit("error: --offline cannot be combined with --no-cache or --refresh")
    try:
        cfg = load_sources(args.sources)
    except (OSError, ValueError, TypeError):
        sys.exit(
            "error: --sources must be a readable news feed JSON config; see docs/integrations.md"
        )
    country = args.country.upper() if args.country else None
    requested_sections = parse_sections(args.sections)
    if (
        requested_sections is not None
        and "national" in requested_sections
        and not country
    ):
        sys.exit("error: --sections national requires --country")
    if (
        requested_sections is not None
        and "life" in requested_sections
        and not (getattr(args, "city", None) or "").strip()
    ):
        sys.exit("error: --sections life requires --city")
    national_feeds = cfg.get("countries", {}).get(country, []) if country else []
    national_feeds = [{**f, "section": "national"} for f in national_feeds]
    if country and not national_feeds:
        sys.exit(
            "error: country has no configured national feeds; confirm feeds during initialization "
            "and add them to the 'countries' map in --sources"
        )
    if args.verify_sources:
        if not country or args.offline:
            sys.exit("error: source verification requires --country and online access")
        return verify_sources(args, national_feeds, country, today, timezone)
    result = collect(args, since, until, timezone, cfg, country, today)
    if args.format == "json":
        output = {
            **result,
            "stories": result["stories"]
            if args.details
            else [compact_story(s, args.max_links) for s in result["stories"]],
        }
        if args.view != "full":
            output = report_view(output, args.view, args.offset, args.limit)
        print(json.dumps(output, ensure_ascii=False, separators=(",", ":")))
    else:
        if args.latest:
            print(
                f"# Latest developments as of {result['as_of']} (not necessarily breaking or independently verified)\n"
            )
        print(
            to_markdown(
                result["stories"],
                since,
                until,
                args.max_items,
                result["failures"],
                args.max_links,
                country,
                requested_sections,
                getattr(args, "city", None),
            ),
            end="",
        )
    if not result["stories"]:
        if requested_sections == ("life",) and not any(
            status.get("status") == "unavailable"
            for status in result.get("source_status", ())
        ):
            return 0
        print("error: no dated news available; coverage is incomplete", file=sys.stderr)
        return 1
    return 0


def verify_sources(args, feeds, country, today, timezone):
    """Setup checks never use archived headlines as evidence of feed health."""
    cache = NewsCache(args.cache_dir, enabled=False)
    fetcher = Fetcher(cache, args.timeout)

    def check(feed):
        try:
            raw = fetch_rss(feed["url"], args.timeout, fetcher.get)
            dated = bucket(
                raw,
                feed["name"],
                "national",
                feed.get("lean", "unrated"),
                today - dt.timedelta(days=34),
                today,
                timezone,
            )
            return {
                "name": feed["name"],
                "status": "verified" if dated else "pending",
                "dated_items": len(dated),
                **({} if dated else {"reason": "no_recent_dated_items"}),
            }
        except Exception as error:
            reason = (
                error.reason
                if isinstance(error, SourceUnavailable)
                else "source_unavailable"
            )
            return {
                "name": feed["name"],
                "status": "pending",
                "dated_items": 0,
                "reason": reason,
            }

    try:
        with ThreadPoolExecutor(max_workers=6) as pool:
            results = list(pool.map(check, feeds))
        ok = bool(results) and all(row["status"] == "verified" for row in results)
        print(
            json.dumps(
                {
                    "country": country,
                    "status": "verified" if ok else "pending",
                    "feeds": results,
                    "fetch": fetcher.stats,
                },
                separators=(",", ":"),
            )
        )
        return 0 if ok else 1
    finally:
        cache.close()


def collect(args, since, until, timezone, cfg, country, today):
    national_feeds = [
        {**f, "section": "national"} for f in cfg.get("countries", {}).get(country, [])
    ]
    city = (getattr(args, "city", None) or "").strip() or None
    region = (getattr(args, "region", None) or "").strip()
    requested_sections = parse_sections(getattr(args, "sections", None))
    active_sections = (
        requested_sections
        if requested_sections is not None
        else tuple(
            ["ai", "major"]
            + (["national"] if country else [])
            + (["life"] if city else [])
        )
    )
    want_ai = "ai" in active_sections
    want_major = "major" in active_sections
    want_national = "national" in active_sections and bool(country)
    want_life = "life" in active_sections and bool(city)
    excluded_urls = load_exclude_urls(getattr(args, "exclude_urls_file", None))
    life_feeds = []
    life_region = region
    if want_life and args.provider in ("all", "rss"):
        location = news_life.resolve_location(
            city,
            region=region,
            cache_dir=None if args.no_cache else args.cache_dir,
            timeout=args.timeout,
            offline=args.offline,
            refresh=args.refresh,
        )
        life_region = location["region"]
        life_feeds = news_life.build_life_feeds(location)
    domain_lean = cfg.get("domain_lean", {})
    items, failures, source_status = [], [], []
    if (
        args.provider == "newsapi"
        and want_ai
        and not args.offline
        and not os.environ.get("NEWS_API_KEY")
    ):
        sys.exit("error: --provider newsapi needs NEWS_API_KEY env var")
    try:
        cache = NewsCache(args.cache_dir, enabled=not args.no_cache)
    except (OSError, sqlite3.Error):
        sys.exit(
            "error: news cache is unavailable; check the cache directory or use --no-cache"
        )
    fetcher = Fetcher(
        cache,
        args.timeout,
        ttl=300 if args.latest else 3600,
        offline=args.offline,
        refresh=args.refresh,
    )
    start = dt.datetime.combine(since, dt.time.min, timezone).astimezone(dt.UTC)
    end = dt.datetime.combine(
        until + dt.timedelta(days=1), dt.time.min, timezone
    ).astimezone(dt.UTC)
    if args.latest:
        end = (args.as_of or dt.datetime.now(dt.UTC)).astimezone(dt.UTC)
        start = end - dt.timedelta(days=1)
    jobs = []
    provider = args.provider
    if provider in ("all", "rss"):
        selected_feeds = [
            feed for feed in cfg["feeds"] if feed["section"] in active_sections
        ] + (national_feeds if want_national else [])
        for feed in selected_feeds:
            jobs.append(
                (
                    feed["name"],
                    feed["section"],
                    feed.get("lean", "unrated"),
                    lambda f=feed: fetch_rss(f["url"], args.timeout, fetcher.get),
                )
            )
        for feed in life_feeds:
            jobs.append(
                (
                    feed["name"],
                    "life",
                    feed.get("lean", "unrated"),
                    lambda f=feed: news_life.fetch_life_rss(
                        f["url"],
                        args.timeout,
                        fetcher.get,
                        is_bing=f.get("is_bing", False),
                        location_terms=f.get("location_terms"),
                        wrong_place_re=f.get("wrong_place_re"),
                    ),
                )
            )
    # Query a UTC envelope, then filter exact local-day boundaries in bucket().
    query_since, query_until = start.date(), (end - dt.timedelta(seconds=1)).date()
    if provider in ("all", "hn") and want_ai:
        query_day = since
        while query_day <= until:
            day_start = dt.datetime.combine(
                query_day, dt.time.min, timezone
            ).astimezone(dt.UTC)
            day_end = dt.datetime.combine(
                query_day + dt.timedelta(days=1), dt.time.min, timezone
            ).astimezone(dt.UTC)
            hs, hu = day_start.date(), (day_end - dt.timedelta(seconds=1)).date()
            jobs.append(
                (
                    "Hacker News",
                    "ai",
                    "unrated",
                    lambda s=hs, u=hu: fetch_hn(s, u, args.timeout, fetch=fetcher.get),
                )
            )
            query_day += dt.timedelta(days=1)
    if provider == "gdelt" and want_ai:
        jobs.append(
            (
                "GDELT",
                "ai",
                "unrated",
                lambda: fetch_gdelt(
                    "artificial intelligence",
                    query_since,
                    query_until,
                    args.timeout,
                    fetch=fetcher.get,
                ),
            )
        )
    if provider == "newsapi" and want_ai:
        jobs.append(
            (
                "NewsAPI",
                "ai",
                "unrated",
                lambda: fetch_newsapi(
                    query_since, query_until, args.timeout, fetch=fetcher.get
                ),
            )
        )

    def run(job):
        label, section, lean, fn = job
        try:
            raw = fn()
            metadata = next(
                (
                    feed
                    for feed in cfg["feeds"] + national_feeds + life_feeds
                    if feed["name"] == label
                ),
                {},
            )
            # Archive the whole feed window, not only requested days.
            archive_start = today - dt.timedelta(days=34)
            dated = bucket(raw, label, section, lean, archive_start, today, timezone)
            if section == "ai":
                dated = [
                    i
                    for i in dated
                    if metadata.get("ai_topic")
                    or is_ai(i["title"] + " " + i.get("summary", ""))
                ]
            for item in dated:
                item["via"] = {
                    "GDELT": "gdelt",
                    "Hacker News": "hn",
                    "NewsAPI": "newsapi",
                }.get(label, "rss")
                item.update(
                    role=metadata.get("role", item.get("role", "journalism")),
                    priority=metadata.get("priority", 0),
                )
            if label in ("GDELT", "Hacker News", "NewsAPI"):
                for item in dated:
                    domain = domain_of(item["url"])
                    item["source"] = domain
                    item["lean"] = domain_lean.get(domain, "unrated")
            warning = None
            if raw and not dated and section != "life":
                warning = f"{label}: no recent dated {section} items"
            status = {
                "source": label,
                "section": section,
                "status": "ok" if dated else "no_recent_dated_items",
                "fetched_items": len(raw),
                "recent_topic_items": len(dated),
                "window_items": sum(
                    start <= iso_pubdate(item["published"]) < end for item in dated
                ),
            }
            if dated and not status["window_items"]:
                status["status"] = "no_window_items"
            return dated, warning, status
        except Exception as error:
            reason = (
                error.reason
                if isinstance(error, SourceUnavailable)
                else type(error).__name__
            )
            return (
                [],
                f"{label}: {reason} (source unavailable)",
                {
                    "source": label,
                    "section": section,
                    "status": "unavailable",
                    "reason": reason,
                },
            )

    try:
        with ThreadPoolExecutor(max_workers=6) as pool:
            for dated, warning, status in pool.map(run, [] if args.offline else jobs):
                source_status.append(status)
                if warning:
                    failures.append(warning)
                items.extend(dated)
        scopes = []
        if provider in ("all", "rss"):
            if want_ai or want_major:
                world_scope = "rss:world:" + context_key(
                    "", "", {"feeds": cfg["feeds"]}
                )
                cache.archive(
                    [
                        i
                        for i in items
                        if i["via"] == "rss"
                        and i["section"] not in ("national", "life")
                    ],
                    world_scope,
                )
                scopes.append(world_scope)
            if want_national:
                national_scope = f"rss:{country}:" + context_key(
                    "", country, {"feeds": [], "countries": {country: national_feeds}}
                )
                cache.archive(
                    [i for i in items if i["section"] == "national"], national_scope
                )
                scopes.append(national_scope)
            if want_life:
                life_scope = news_life.life_scope(city, life_region)
                cache.archive([i for i in items if i["section"] == "life"], life_scope)
                scopes.append(life_scope)
            if provider == "all" and want_ai:
                cache.archive([i for i in items if i["via"] == "hn"], "hn")
                scopes.append("hn")
        elif want_ai:
            cache.archive(items, provider)
            scopes = [provider]
        archived = cache.articles(start, end, scopes) if scopes else []
        if requested_sections is not None:
            archived = [
                item for item in archived if item["section"] in requested_sections
            ]
        discovery = [
            item
            for item in archived
            if item.get("date_basis") in ("submitted", "first_seen")
        ]
        known = (
            cache.publication_times([item["url"] for item in discovery], scopes)
            if scopes and discovery
            else {}
        )

        def resurfaced_item(item):
            return (
                item.get("date_basis") in ("submitted", "first_seen")
                and item["url"] in known
                and (
                    not start <= known[item["url"]] < end
                    or known[item["url"]].astimezone(timezone).date()
                    != iso_pubdate(item["published"]).astimezone(timezone).date()
                )
            )

        resurfaced = sum(resurfaced_item(item) for item in discovery)
        archived = [item for item in archived if not resurfaced_item(item)]
        # Recompute local dates so changing --timezone does not corrupt attribution.
        for item in archived:
            item["date"] = (
                iso_pubdate(item["published"]).astimezone(timezone).date().isoformat()
            )
            if args.latest:
                item["period"] = "latest"
        uniq = {}
        for item in sorted(archived, key=lambda i: i.get("via", "rss") != "rss"):
            uniq.setdefault((item["section"], item["url"]), item)
        groups = group_stories(list(uniq.values()), exclude_urls=excluded_urls)
        stories = select_stories(groups, args.max_items)
        # Drop life candidates whose URL is already picked in major/national/ai.
        picked_non_life_urls = {
            news_life.dedupe_url(src["url"])
            for s in stories
            if s["section"] != "life"
            for src in s["sources"]
        }
        if picked_non_life_urls:
            groups = [
                g
                for g in groups
                if g["section"] != "life"
                or not any(
                    news_life.dedupe_url(src["url"]) in picked_non_life_urls
                    for src in g["sources"]
                )
            ]
        failures.extend(sorted(set(fetcher.warnings)))
        if args.offline:
            failures.append("offline: saved headlines only; no live coverage check")
        coverage = coverage_for(
            stories, since, until, country, requested_sections, city
        )
        result = {
            "since": since.isoformat(),
            "until": until.isoformat(),
            "timezone": args.timezone,
            "country": country,
            **({"city": city} if city else {}),
            "failures": failures,
            "coverage": coverage,
            "fetch": fetcher.stats,
            "stories": stories,
            "source_status": source_status,
            "selection": {
                "policy": POLICY,
                "candidate_counts": coverage_for(
                    groups, since, until, country, requested_sections, city
                ),
                "selected_counts": coverage,
                "importance_is_heuristic": True,
                "resurfaced_discovery_items_excluded": resurfaced,
            },
        }
        if requested_sections is not None:
            result["sections_requested"] = list(requested_sections)
        if args.audit:
            ranked = rank_stories(groups)
            sampled = [
                story
                for section in active_sections
                for story in [row for row in ranked if row["section"] == section][:10]
            ]
            result["candidates"] = [
                compact_story(story, args.max_links) for story in sampled
            ]
            result["candidates_truncated"] = len(sampled) < len(ranked)
        if args.latest:
            result.update(
                scope="latest_24h",
                as_of=end.astimezone(timezone).isoformat(timespec="seconds"),
                response_cache_ttl_seconds=300,
            )
        if cfg.get("editorial_review"):
            # A wider pool than the heuristic picks, for the assistant's own selection.
            ranked = rank_stories(groups)
            pool = [
                story
                for key in sorted({period(row) for row in ranked})
                for section in active_sections
                for story in [
                    row
                    for row in ranked
                    if period(row) == key and row["section"] == section
                ][:30]
            ]
            result.update(
                candidates=[compact_story(story, args.max_links) for story in pool],
                candidates_truncated=len(pool) < len(ranked),
            )
        return result
    finally:
        cache.close()


if __name__ == "__main__":
    sys.exit(main())
