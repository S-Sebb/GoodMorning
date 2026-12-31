"""Pure-data briefing edition helpers and authorized publisher image caching."""

import argparse
import json
import re
import sqlite3
from datetime import date as Date
from pathlib import Path

from goodmorning.news.news_cache import feed_images
from goodmorning.paths import WEB_ASSETS
from goodmorning.runtime_files import cache_path

from . import briefing_document as native
from .briefing_images import MAX_PREVIEW_URLS, cache_previews, cached_previews

ASSETS = WEB_ASSETS
KINDS = {"gm": "Morning", "gn": "Evening"}

TOP_BANDS = ("celebration", "weather")
RANK = {
    "celebration": 0,
    "weather": 1,
    "schedule": 2,
    "tomorrow": 2,
    "attention": 3,
    "reminders": 3,
    "today": 4,
    "tasks": 4,
    "must-do": 4,
    "nice-to-do": 4,
    "still-open": 4,
    "news": 5,
    "stocks": 6,
}

LOADER_SCENE_NAMES = frozenset(
    {
        "weather",
        "news",
        "schedule",
        "tasks",
        "attention",
        "today",
        "anime",
        "games",
        "stocks",
        "letter",
    }
)
LOADER_LAYOUTS = {
    "tomorrow": "schedule",
    "reminders": "attention",
    "notes": "attention",
    "must-do": "tasks",
    "nice-to-do": "tasks",
    "still-open": "tasks",
}


def visible_text(source):
    """Hide bookkeeping tokens without changing saved data or link targets."""
    return re.sub(
        r"(?<![\w/])(?:ib_[0-9a-f]{16,64}|ses_[A-Za-z0-9]+|(?:task|todo)_[0-9a-f]{16,64})(?!\w)",
        "",
        source,
    )


def rows(section, tag):
    return [row for block in section[1] if block[0] == tag for row in block[1]]


def one_line(section):
    """A line or two of content: a section of one short paragraph (an empty schedule) or a single short reminder."""
    blocks = section[1]
    if blocks and all(block[0] == "p" for block in blocks):
        words = " ".join(block[1] for block in blocks)
    elif len(blocks) == 1 and blocks[0][0] == "decisions" and len(blocks[0][1]) == 1:
        words = " ".join(blocks[0][1][0][2:])
    else:
        return False
    return len(words) <= 140


def loader_scene(layout):
    return LOADER_LAYOUTS.get(
        layout, layout if layout in LOADER_SCENE_NAMES else "tasks"
    )


def build(runtime, date, fetch_images=False, include_assets=False, kind=None):
    if Date.fromisoformat(date).isoformat() != date:
        raise ValueError("Use an ISO YYYY-MM-DD date")
    if kind is not None and kind not in KINDS:
        raise ValueError("Unknown edition kind")
    sources = {}
    for selected in [kind] if kind else KINDS:
        path = native.source_path(runtime, date, selected)
        if path.is_file():
            sources[selected] = path.read_bytes()
    if not sources:
        raise ValueError("No saved morning or evening briefing for this date")
    documents = {
        k: native.parse(source.decode("utf-8")) for k, source in sources.items()
    }
    urls = list(
        dict.fromkeys(
            url for document in documents.values() for url in native.news_urls(document)
        )
    )[:MAX_PREVIEW_URLS]
    covers = [
        url for document in documents.values() for url in native.cover_urls(document)
    ]
    cache = runtime / "browser-images" / date
    if fetch_images and urls:
        try:
            hints = feed_images(str(cache_path()), urls)
        except (ValueError, sqlite3.Error):
            hints = {}  # The archive only adds a fallback; previews still work without it.
        cache_previews(urls, cache, runtime / "browser-images" / "objects", hints)
    _, image_files = cached_previews(
        cache, urls + covers, responsive=not include_assets
    )
    files = dict(image_files)
    for k in documents:
        files[k + ".json"] = sources[k]
    return files


def main():
    parser = argparse.ArgumentParser(
        description="Cache publisher previews for saved native editions; never export webpages."
    )
    parser.add_argument("--secretary-dir", type=Path, required=True)
    parser.add_argument("--date", required=True)
    parser.add_argument(
        "--fetch-images",
        action="store_true",
        required=True,
        help="Explicitly authorize public publisher-image requests",
    )
    args = parser.parse_args()
    files = build(
        args.secretary_dir.expanduser().resolve(),
        args.date,
        fetch_images=True,
        include_assets=False,
    )
    print(
        json.dumps(
            {
                "date": args.date,
                "publisher_images": sum(name.startswith("media/") for name in files),
                "exported": False,
            }
        ),
        flush=True,
    )


if __name__ == "__main__":
    main()
