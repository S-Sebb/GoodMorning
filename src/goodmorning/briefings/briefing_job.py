"""Code-owned browser workflow context and incremental authoring commands."""

import argparse
import contextvars
import io
import json
import os
import re
import shlex
import sqlite3
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor, as_completed
from contextlib import contextmanager, redirect_stdout
from copy import deepcopy
from pathlib import Path

from goodmorning.records import celebrations, letters
from goodmorning.runtime_files import atomic_text, runtime_lock, secretary_path
from goodmorning.weather import outlook_text
from goodmorning.web import language as ui

from . import briefing_document as native
from . import briefing_guides
from .briefing_document import is_life_category
from .briefing_replacement import ReplacementConflictError
from .briefing_stream import (
    DEFAULT_PLANS,
    LEGACY_PLANS,
    bounded_json,
    load,
    paths,
    publish,
    require_final,
)


def context_path(runtime, identifier):
    if not isinstance(identifier, str) or not re.fullmatch("[a-f0-9]{32}", identifier):
        raise ValueError("Invalid job")
    directory = Path(runtime).expanduser().resolve() / "browser-jobs"
    target = directory / (identifier + ".context.json")
    if directory.is_symlink() or target.is_symlink() or target.resolve() != target:
        raise ValueError("Unsafe browser context path")
    return target


def owned(runtime, identifier, session):
    directory, target, job = paths(runtime, identifier)
    if not session or session != job.get("session"):
        raise ValueError("This browser job belongs to a different session")
    if job["state"] == "complete":
        raise ValueError(
            "This browser job is complete; stop without fetching or rewriting it"
        )
    context = bounded_json(context_path(runtime, identifier), 300_000)
    if (context["date"], context["workflow"]) != (job["date"], job["kind"]):
        raise ValueError("Browser context does not match its job")
    if context.get("awaiting"):
        raise ValueError("Browser feedback is still required")
    if context.get("cancelled"):
        raise ValueError("This browser job was cancelled; stop")
    return directory, target, job, context


def session_job(runtime, session):
    """Bind active browser actors even when a model omits the read recipe's flag."""
    registry = Path(runtime) / "browser-jobs/jobs.json"
    if not session or not registry.exists():
        return None
    jobs = bounded_json(registry, 2_000_000)
    identifiers = {
        job["id"]
        for job in jobs.values()
        if job.get("session") == session
        and job.get("state") in ("starting", "running", "uncertain")
        and context_path(runtime, job["id"]).exists()
        and bounded_json(context_path(runtime, job["id"]), 300_000).get(
            "document_version"
        )
        == 2
    }
    if len(identifiers) > 1:
        raise ValueError(
            "browser_job_ambiguous: inspect this actor's owning job before reading"
        )
    return next(iter(identifiers), None)


def require_section(runtime, identifier, session, kind, date, section):
    _, target, job, context = owned(runtime, identifier, session)
    if (kind, date) != (job["kind"], job["date"]) or not section:
        raise ValueError(
            "browser_section_scope: use the owning job's edition, pinned date and explicit section"
        )
    checkpoint = load(target)
    if not checkpoint:
        raise ValueError(
            "browser_section_not_ready: initialize the preview before section reads"
        )
    position = len(checkpoint["outcomes"])
    if position == len(checkpoint["plan"]):
        raise ValueError(
            "browser_sections_resolved: finish the job; no further section reads"
        )
    expected = checkpoint["plan"][position][0]
    reconcile = (
        kind == "gn"
        and expected == "today"
        and section == "tasks"
        and not context.get("regenerating")
    )
    if section != expected and not reconcile:
        raise ValueError(
            f"browser_section_not_ready: publish {expected} before reading {section}; this is not a provider failure"
        )
    return context.get("website_language", "en")


def default_plan(context):
    plan = deepcopy(
        (DEFAULT_PLANS if context.get("document_version") == 2 else LEGACY_PLANS)[
            context["workflow"]
        ]
    )
    selected = context.get("website_language", "en")
    for item in plan:
        item[1] = ui.text(item[1], lang=selected)
        if item[0] == "news":
            item[1] = ui.text(
                "News — as of {time}",
                lang=selected,
                time=context["news"]["as_of"][11:16],
            )
    if (
        context["workflow"] == "gn"
        and context.get("document_version") == 2
        and context.get("anime", {}).get("enabled")
    ):
        plan.append(["anime", ui.text(native.TITLES["anime"], lang=selected)])
    if (
        context["workflow"] == "gn"
        and context.get("document_version") == 2
        and context.get("games", {}).get("enabled")
    ):
        plan.append(["games", ui.text(native.TITLES["games"], lang=selected)])
    if (
        context["workflow"] == "gn"
        and context.get("document_version") == 2
        and context.get("stocks", {}).get("enabled")
    ):
        plan.append(["stocks", ui.text(native.TITLES["stocks"], lang=selected)])
    if context.get("document_version") == 2 and context.get("weekly_letter", {}).get(
        "week"
    ):
        plan.append(["letter", ui.text(native.TITLES["letter"], lang=selected)])
    if context.get("document_version") == 2 and context.get("celebrations"):
        plan.insert(
            0, ["celebration", ui.text(native.TITLES["celebration"], lang=selected)]
        )
    return plan


def late_intro(context):
    """The greeting and opening speak to what the edition holds (the morning headline names today's top item),
    so v2 editions write them at finish from the verified sections."""
    return context.get("document_version") == 2


def next_step(runtime, identifier, session, context, checkpoint):
    """One compact recipe; no speculative flags or whole-briefing fetching."""
    command = [
        "python",
        "scripts/goodmorning.py",
        "job",
        "--secretary-dir",
        str(runtime),
        "--job",
        identifier,
        "--session",
        session,
    ]
    if not checkpoint:
        if context.get("document_version") == 2:
            return {
                "action": "init",
                "command": shlex.join(command + ["init"]),
                "input": {}
                if late_intro(context)
                else {"greeting": "…", "opening": "…"},
            }
        instruction = "Initialize now, before any provider or additional record reads. Use the supplied default plan unchanged; do not reorder, add or remove sections. Translate plan titles only if needed for the pinned language, preserving order."
        if context.get("regenerating"):
            instruction += (
                " This is an explicitly authorized replacement, not a duplicate run. Reuse saved feedback and current records; "
                "do not replay daily, inbox, project or calendar mutations, or renew earlier execution consent. "
                "The final helper owns snapshot replacement; v2 never schedules tasks from it."
            )
        return {
            "action": "init",
            "command": shlex.join(command + ["init"]),
            "input": {"greeting": "…", "opening": "…", "plan": default_plan(context)},
            "instruction": instruction,
        }
    position = len(checkpoint["outcomes"])
    if position == len(checkpoint["plan"]):
        return {
            "action": "finish",
            "command": shlex.join(command + ["finish"]),
            "input": {"greeting": "…", "opening": "…", "notes": {}}
            if late_intro(context)
            else {},
        }
    tag, title = checkpoint["plan"][position]
    reads = []
    selected = context["paths"]
    if tag == "weather":
        reads.append(
            shlex.join(
                [
                    "python",
                    "scripts/goodmorning.py",
                    "weather",
                    "--secretary-dir",
                    str(runtime),
                    "--city",
                    context["city"],
                    "--cache-dir",
                    selected["cache"],
                ]
                + (
                    ["--day", context["tomorrow"]]
                    if context["workflow"] == "gn"
                    else []
                )
            )
        )
    elif tag == "news":
        shown = shown_news(runtime, context["date"])
        exclude_file = None
        if shown:
            exclude_file = context_path(runtime, identifier).with_name(
                identifier + ".exclude_urls.txt"
            )
            atomic_text(exclude_file, "\n".join(sorted(shown)) + "\n")
        city = (context.get("city") or "").strip()
        region = (context.get("region") or "").strip()
        for idx, country in enumerate(context["news"]["countries"]):
            read = [
                "python",
                "scripts/goodmorning.py",
                "news",
                "--country",
                country,
                "--timezone",
                context["timezone"],
                "--cache-dir",
                selected["cache"],
                "--latest",
                "--as-of",
                context["news"]["as_of"],
                "--format",
                "json",
                "--view",
                "sections",
            ]
            if idx == 0 and city:
                read += ["--city", city]
                if region:
                    read += ["--region", region]
            if idx > 0:
                read += ["--sections", "national"]
            if exclude_file is not None:
                read += ["--exclude-urls-file", str(exclude_file)]
            if context["news"].get("sources"):
                read += ["--sources", context["news"]["sources"]]
            reads.append(shlex.join(read))
    elif (
        context.get("document_version", 1) == 1
        and tag in ("schedule", "tomorrow")
        and selected.get("calendar_db")
    ):
        reads.append(
            shlex.join(
                [
                    "python",
                    "scripts/goodmorning.py",
                    "calendar",
                    "--secretary-dir",
                    str(runtime),
                    "--db",
                    selected["calendar_db"],
                    "--from",
                    context["tomorrow"] if tag == "tomorrow" else context["date"],
                    "--days",
                    "1" if tag == "tomorrow" else "3",
                    "--timezone",
                    context["timezone"],
                    "--json",
                    "--details",
                ]
            )
        )
    elif tag == "anime":
        reads.append(
            shlex.join(
                [
                    "python",
                    "scripts/goodmorning.py",
                    "anime",
                    "--secretary-dir",
                    str(runtime),
                    "--date",
                    context["date"],
                    "--timezone",
                    context["timezone"],
                    "--website-language",
                    context.get("website_language", "en"),
                    "--cache-dir",
                    selected["cache"],
                ]
            )
        )
    elif tag in ("games", "stocks"):
        reads.append(
            shlex.join(
                [
                    "python",
                    "scripts/goodmorning.py",
                    tag,
                    "--secretary-dir",
                    str(runtime),
                    "--date",
                    context["date"],
                    "--timezone",
                    context["timezone"],
                    "--website-language",
                    context.get("website_language", "en"),
                    "--cache-dir",
                    selected["cache"],
                ]
            )
        )
    elif tag == "letter":
        reads.append(
            shlex.join(
                [
                    "python",
                    "scripts/goodmorning.py",
                    "letter",
                    "--secretary-dir",
                    str(runtime),
                    "--week",
                    context["weekly_letter"]["week"],
                    "--website-language",
                    context.get("website_language", "en"),
                ]
            )
        )
    elif context.get("document_version") == 2 and tag in (
        "schedule",
        "tasks",
        "attention",
        "today",
    ):
        read_command = [
            "python",
            "scripts/goodmorning.py",
            "task",
            "--secretary-dir",
            str(runtime),
            "--briefing",
            context["workflow"],
            "--date",
            context["date"],
            "--browser-job",
            identifier,
            "--session",
            session,
            "--section",
            tag,
            "--website-language",
            context.get("website_language", "en"),
        ]
        today_command = read_command + (["--limit", "200"] if tag == "today" else [])
        reads.append(shlex.join(today_command))
        feedback = context.get("feedback") or {}
        if (
            tag == "today"
            and not context.get("regenerating")
            and (
                feedback.get("progress")
                or feedback.get("details")
                not in ("No other updates", "No updates today", None)
            )
        ):
            # The Tasks read gives each reported action's id and revision, so no lookup per task is needed.
            candidates = read_command.copy()
            candidates[candidates.index("--section") + 1] = "tasks"
            reads.insert(0, shlex.join(candidates))
    instruction = (
        "Use saved context first. Run only this section's read recipes and required pages/review, "
        "then publish it before collecting any later section. Do not batch future sections' reads."
    )
    if context.get("document_version", 1) == 1 and tag in ("schedule", "tomorrow"):
        instruction += (
            " Legacy preview: review active inbox/project constraints; preserve flexible rows "
            "[date,status,title,detail], TBC appointments and existing history; no automatic rollover. "
            "No timed appointments does not mean a free day."
        )
    action = {
        "action": "publish",
        "command": shlex.join(command + ["publish"]),
        "position": position,
        "section": [tag, title],
        "read": reads,
    }
    if tag == "letter":
        action["input"] = (
            {"position": position}
            if letters.load(runtime, context["weekly_letter"]["week"])
            else {"position": position, "letter": {"opening": "…", "signoff": "…"}}
        )
    elif tag == "celebration":
        lang = context.get("website_language", "en")
        action["celebrations"] = [
            dict(
                zip(
                    ("headline", "line"),
                    celebrations.words(
                        item,
                        lambda words, **values: ui.text(words, lang=lang, **values),
                        lang,
                    ),
                )
            )
            for item in context["celebrations"]
        ]
        action["input"] = {"position": position, "celebration": {"wish": "…"}}
    elif context.get("document_version") == 2:
        # A filled example: string placeholders led models to send blocks/note as separate keys or unwrapped weather cards.
        if tag == "weather":
            blocks = (
                [["outlook"]]
                if context["workflow"] == "gn"
                else [
                    [
                        "weather",
                        [
                            [card, "…"]
                            for card in ("temperature", "precipitation", "air")
                        ],
                    ]
                ]
            )
        elif tag == "news":
            story = [["Headline", "Summary", [["Source", "URL_FROM_READ"]]]]
            blocks = [
                ["news", "AI", story],
                ["news", "World", story],
                *[
                    ["news", country, story, country]
                    for country in context.get("news", {}).get("countries", [])
                ],
            ]
            city = (context.get("city") or "").strip()
            if city:
                city_short = city.split(",", 1)[0].strip()
                if context.get("website_language") == "zh-CN":
                    life_label = (
                        f"本地生活 · {city_short}" if city_short else "本地生活"
                    )
                else:
                    life_label = f"Life · {city_short}" if city_short else "Life"
                blocks.append(["news", life_label, story])
        else:
            blocks = [["p", "…"]]
        action["input"] = {"position": position, "section": [tag, blocks, "", title]}
    else:
        action["instruction"] = instruction
    return action


def activity_path(runtime, identifier):
    return context_path(runtime, identifier).with_name(identifier + ".activity.json")


def timings_path(runtime, identifier):
    return context_path(runtime, identifier).with_name(identifier + ".timings.jsonl")


def timed(runtime, identifier, step, **values):
    """Append one timestamped step, so read and model-turn times per section can be measured (#220).
    Private to the account, beside the job's context file and kept as long as it is."""
    line = (
        json.dumps(
            {"step": step, **values, "at": round(time.time(), 3)}, separators=(",", ":")
        )
        + "\n"
    )
    fd = os.open(
        timings_path(runtime, identifier),
        os.O_WRONLY | os.O_CREAT | os.O_APPEND | os.O_NOFOLLOW,
        0o600,
    )
    with os.fdopen(fd, "a", encoding="utf-8") as log:
        log.write(line)


def note(runtime, identifier, step, **values):
    """Record the step code is on, for the waiting page. Only code writes it, so it never overstates progress."""
    atomic_text(
        activity_path(runtime, identifier),
        json.dumps({"step": step, **values}, separators=(",", ":")),
    )
    timed(runtime, identifier, step, **values)


def weather_frame_path(runtime, identifier):
    return context_path(runtime, identifier).with_name(identifier + ".weather.json")


def save_weather_frame(runtime, identifier, command, results):
    """Keep the read the weather step used (the evening's card, or the morning's figures and hourly frame).

    Publishing fills the cards from it, so their facts never come from the model."""
    path = weather_frame_path(runtime, identifier)
    read = None
    if results and results[0]["exit"] == 0:
        output = run_reads([command + " --json"])[0]["output"]
        if isinstance(output, dict) and output.get("outlook"):
            # The evening card carries tomorrow's hourly frame, so the page charts the same hours it summarizes.
            read = output["outlook"] + (
                [output["frame"]] if output.get("frame") else []
            )
        else:
            read = output if isinstance(output, dict) else None
    if read:
        atomic_text(path, json.dumps(read, separators=(",", ":")))
    else:
        path.unlink(missing_ok=True)


def with_weather_frame(runtime, identifier, section, language):
    """The section as saved: code fills the evening's ["outlook"] card, or each morning card's value and the read's frame.

    The morning model sends only [type, detail] rows."""
    try:
        read = json.loads(weather_frame_path(runtime, identifier).read_text())
    except (OSError, ValueError):
        return section
    blocks = (
        section[1]
        if isinstance(section, list)
        and len(section) > 1
        and isinstance(section[1], list)
        else []
    )
    for index, block in enumerate(blocks):
        if block == ["outlook"] and isinstance(read, list):
            section = deepcopy(section)
            section[1][index] = read
            break
        if (
            isinstance(block, list)
            and block[:1] == ["weather"]
            and len(block) == 2
            and isinstance(read, dict)
            and isinstance(block[1], list)
        ):
            values = native.weather_values(
                read, lambda words, **fill: ui.text(words, lang=language, **fill)
            )
            rows = [
                [row[0], values[row[0]], row[1] if len(row) == 2 else row[2]]
                if isinstance(row, list)
                and 2 <= len(row) <= 4
                and isinstance(row[0], str)
                and row[0] in values
                else row
                for row in block[1]
            ]
            section = deepcopy(section)
            section[1][index] = ["weather", rows] + (
                [read["frame"]] if read.get("frame") else []
            )
            break
    return section


def without_cards(section):
    """The evening Today section as the model writes it: its words, without any card block."""
    if not (
        isinstance(section, list) and len(section) > 1 and isinstance(section[1], list)
    ):
        return section
    return [
        section[0],
        [
            block
            for block in section[1]
            if not (isinstance(block, list) and block[:1] == ["actions"])
        ],
        *section[2:],
    ]


def with_today_cards(runtime, identifier, session, context, checkpoint, section):
    """Code places the Today cards first, from a read taken now, after any task writes this step made.

    The model sends only its paragraph and note, so it never copies or rereads the cards."""
    command = next(
        read
        for read in next_step(runtime, identifier, session, context, checkpoint)["read"]
        if "--section today" in read
    )
    rows = []
    offset = 0
    seen_offsets = set()
    while True:
        page_command = command if offset == 0 else f"{command} --offset {offset}"
        result = run_reads([page_command])[0]
        if result["exit"] != 0 or not isinstance(result["output"], dict):
            raise ValueError(
                "The Today read failed while placing its cards: "
                + json.dumps(result["output"], ensure_ascii=False)[:500]
            )
        output = result["output"]
        block = output.get("block")
        if isinstance(block, list) and len(block) == 2 and block[0] == "actions":
            rows.extend(block[1])
        next_offset = output.get("next_offset")
        if next_offset is None or next_offset in seen_offsets:
            break
        seen_offsets.add(next_offset)
        offset = next_offset
    section = without_cards(section)
    if rows:
        chunks = [["actions", rows[i : i + 200]] for i in range(0, len(rows), 200)]
        section[1][:0] = chunks
    return section


def letter_section(runtime, job, context, payload):
    """The briefing's notice for the letter it carries, saving the letter first so the notice never promises a missing one."""
    if set(payload) - {"position", "letter"}:
        raise ValueError(
            'Publish the weekly letter as {"position":N,"letter":{"opening":"…","signoff":"…"}}, or {"position":N} as its guide says'
        )
    week = context["weekly_letter"]["week"]
    letter = letters.load(runtime, week)
    if letter is None:
        try:
            letters.facts(runtime, week, context.get("website_language", "en"))
        except (ValueError, OSError, KeyError, sqlite3.Error):
            return [
                "letter",
                [["letter", week, None]],
            ]  # Records could not be read: no letter this week.
        if "letter" not in payload:
            raise ValueError(
                'This week\'s records were read: write the letter as {"position":N,"letter":{"opening":"…","signoff":"…"}}'
            )
        letter = letters.save(
            runtime,
            week,
            payload["letter"],
            context.get("website_language", "en"),
            job["date"],
        )
    return ["letter", [["letter", week, letters.counts(letter)]]]


def celebration_section(runtime, job, context, payload):
    """Today's celebration card: code's facts, the secretary's wish and name. Milestones are remembered as shown."""
    if (
        set(payload) != {"position", "celebration"}
        or not isinstance(payload["celebration"], dict)
        or set(payload["celebration"]) != {"wish"}
    ):
        raise ValueError(
            'Publish the celebration as {"position":N,"celebration":{"wish":"…"}}'
        )
    section = [
        "celebration",
        [
            [
                "celebration",
                context["celebrations"],
                payload["celebration"]["wish"],
                context.get("profile", {}).get("secretary_name", ""),
            ]
        ],
    ]
    native.block(section[1][0], "celebration")
    celebrations.remember(runtime, job["date"], context["celebrations"])
    return section


def read_count(runtime, job, tag, results):
    """Items the section's reads returned, when their shape says so plainly."""
    if tag in ("anime", "games", "stocks"):
        from importlib import import_module

        return len(import_module("goodmorning." + tag).saved_rows(runtime, job["date"]))
    outputs = [
        result["output"]
        for result in results
        if result["exit"] == 0 and isinstance(result["output"], dict)
    ]
    if tag == "news":
        stories = [
            len(value.get("selected", []))
            for output in outputs
            for value in output.get("sections", {}).values()
            if isinstance(value, dict)
        ]
        return sum(stories) if stories else None
    if (
        tag in ("schedule", "tasks", "attention", "today")
        and outputs
        and isinstance(outputs[-1].get("total"), int)
    ):
        return outputs[-1]["total"]
    return None


def quiet_evening(context, results):
    """Today's read found no outcome cards and the user reported nothing."""
    feedback = context.get("feedback") or {}
    read = results[-1] if results else {}
    return (
        read.get("exit") == 0
        and isinstance(read.get("output"), dict)
        and read["output"].get("block") is None
        and not feedback.get("completed")
        and not feedback.get("progress")
        and feedback.get("details") in ("No other updates", "No updates today", None)
    )


SUMMARY_SECTIONS = (
    "today",
    "weather",
    "schedule",
    "tasks",
    "attention",
    "news",
    "anime",
    "games",
    "stocks",
)

NOTE_SECTIONS = (
    "weather",
    "schedule",
    "tasks",
    "attention",
    "news",
    "stocks",
    "anime",
    "games",
    "today",
)

_FAILED_SECTION_MARKERS = (
    "could not be",
    "couldn't",
    "couldn’t",
    "unavailable",
    "无法获取",
    "没能查到",
    "没能获取",
)


def _is_failed_section(section):
    blocks = section[1] if len(section) > 1 and isinstance(section[1], list) else []
    if len(blocks) == 1 and isinstance(blocks[0], list) and blocks[0][:1] == ["p"]:
        body = str(blocks[0][1] if len(blocks[0]) > 1 else "").lower()
        return any(marker in body for marker in _FAILED_SECTION_MARKERS)
    return False


def compact_block(block, lang):
    """Compact representation of a published block for finish grounding without bulky frames or cover URLs."""
    if not isinstance(block, list) or not block:
        return block
    kind = block[0]
    if kind == "outlook" and len(block) >= 8:
        say = lambda words, **values: ui.text(words, lang=lang, **values)
        words = outlook_text(block, say)
        parts = [f"{block[1]}–{block[2]}°C"]
        if isinstance(block[3], str) and block[3]:
            parts.append(f"sky: {block[3]}")
        parts.append(words["sky"])
        for key in ("compare", "alert"):
            if words[key]:
                parts.append(words[key])
        if words["bring"]:
            parts.append(", ".join(words["bring"]))
        frame = block[8] if len(block) > 8 and isinstance(block[8], dict) else None
        forecast_as_of = (frame or {}).get("as_of", {}).get("forecast")
        if isinstance(forecast_as_of, list) and len(forecast_as_of) == 2:
            parts.append(
                f"as of {forecast_as_of[0]}" + (" (stale)" if forecast_as_of[1] else "")
            )
        return ["outlook", "; ".join(parts)]
    if kind == "weather" and len(block) >= 2:
        frame = block[2] if len(block) > 2 and isinstance(block[2], dict) else None
        if frame and frame.get("as_of"):
            return ["weather", block[1], {"as_of": frame["as_of"]}]
        return ["weather", block[1]]
    if kind == "episodes" and len(block) >= 2 and isinstance(block[1], list):
        return [
            "episodes",
            [row[:7] if isinstance(row, list) else row for row in block[1]],
        ]
    if kind == "deals" and len(block) >= 2 and isinstance(block[1], list):
        return [
            "deals",
            [row[:6] if isinstance(row, list) else row for row in block[1]],
        ]
    if kind == "news" and len(block) >= 3 and isinstance(block[2], list):
        return [
            "news",
            block[1],
            [row[0] for row in block[2][:5] if isinstance(row, list) and row],
        ]
    return block


def published_summaries(document):
    """Compact summaries of published sections so finish has verified facts for headline and hello."""
    lang = document.get("lang", "en")
    return [
        {
            "section": section[0],
            "blocks": [compact_block(block, lang) for block in section[1]],
        }
        for section in document.get("sections", [])
        if isinstance(section, list)
        and len(section) >= 2
        and section[0] in SUMMARY_SECTIONS
    ]


def auto_section_outcome(runtime, identifier, context, tag, title, results):
    """Deterministic code-owned v2 section outcome: ('skip', None), ('publish', section), or (None, None)."""
    if tag == "today":
        return ("skip", None) if quiet_evening(context, results) else (None, None)
    if tag == "weather":
        if context["workflow"] == "gn" and results and results[0]["exit"] == 0:
            lang = context.get("website_language", "en")
            section = with_weather_frame(
                runtime, identifier, ["weather", [["outlook"]], "", title], lang
            )
            if section[1][0] != ["outlook"]:
                return ("publish", section)
        return (None, None)
    read = results[-1] if results else {}
    output = (
        read.get("output")
        if read.get("exit") == 0 and isinstance(read.get("output"), dict)
        else None
    )
    if output is None:
        return (None, None)
    if tag == "schedule":
        block = output.get("block")
        if (
            not output.get("warnings")
            and output.get("next_offset") is None
            and isinstance(block, list)
            and block
            and (block[0] != "events" or bool(block[1]))
        ):
            return ("publish", ["schedule", [block], "", title])
        return (None, None)
    if tag == "tasks":
        block = output.get("block")
        if (
            isinstance(block, list)
            and block
            and not output.get("fallback")
            and not output.get("errands")
            and output.get("next_offset") is None
        ):
            if output.get("total") == 0:
                return ("skip", None)
            if output.get("total", 0) > 0:
                return ("publish", ["tasks", [block], "", title])
        return (None, None)
    if tag == "attention":
        block = output.get("block")
        if isinstance(block, list) and block and output.get("next_offset") is None:
            if output.get("total") == 0:
                return ("skip", None)
            if output.get("total", 0) > 0:
                return ("publish", ["attention", [block], "", title])
        return (None, None)
    if tag in ("anime", "games", "stocks"):
        block = output.get("block")
        if block is not None and (tag != "stocks" or not output.get("not_found")):
            return ("publish", [tag, [block], "", title])
        return (None, None)
    return (None, None)


class _ThreadStream:
    """Route sys.stdout/sys.stderr per thread while concurrent reads capture output."""

    def __init__(self, fallback):
        self._fallback = fallback
        self._local = threading.local()

    def bind(self, buffer):
        previous = getattr(self._local, "buffer", None)
        self._local.buffer = buffer
        return previous

    def restore(self, previous):
        if previous is None:
            self._local.__dict__.pop("buffer", None)
        else:
            self._local.buffer = previous

    def _target(self):
        return getattr(self._local, "buffer", None) or self._fallback

    def write(self, data):
        return self._target().write(data)

    def writelines(self, lines):
        return self._target().writelines(lines)

    def flush(self):
        return self._target().flush()

    def isatty(self):
        return self._target().isatty()

    def __getattr__(self, name):
        return getattr(self._target(), name)


_REAL_THREAD = threading.Thread
_READ_PROGRESS = contextvars.ContextVar("goodmorning_read_progress", default=None)
AUTO_CHAIN_BUDGET_S = 35.0
NETWORK_SECTIONS = ("weather", "news", "anime", "games", "stocks")
_FATAL_PUBLISH_ERRORS = (
    "Invalid job",
    "Unknown job",
    "Unsafe ",
    "This browser job was replaced",
    "Job no longer accepts previews",
    "A saved edition already exists",
    "Preview advanced",
)
_CAPTURE_LOCK = threading.Lock()
_CAPTURE_DEPTH = 0
_ORIG_STREAMS = None
_PROXY_STREAMS = None


@contextmanager
def _captured_stdio():
    global _CAPTURE_DEPTH, _ORIG_STREAMS, _PROXY_STREAMS
    output, errors = io.StringIO(), io.StringIO()
    with _CAPTURE_LOCK:
        if _CAPTURE_DEPTH == 0:
            _ORIG_STREAMS = (sys.stdout, sys.stderr)
            _PROXY_STREAMS = (_ThreadStream(sys.stdout), _ThreadStream(sys.stderr))
            sys.stdout, sys.stderr = _PROXY_STREAMS
        _CAPTURE_DEPTH += 1
        out_proxy, err_proxy = _PROXY_STREAMS
    prev_out = out_proxy.bind(output)
    prev_err = err_proxy.bind(errors)
    try:
        yield output, errors
    finally:
        out_proxy.restore(prev_out)
        err_proxy.restore(prev_err)
        with _CAPTURE_LOCK:
            _CAPTURE_DEPTH -= 1
            if _CAPTURE_DEPTH == 0:
                sys.stdout, sys.stderr = _ORIG_STREAMS
                _ORIG_STREAMS = None
                _PROXY_STREAMS = None


def _run_one_read(command):
    from goodmorning.cli import main as cli

    with _captured_stdio() as (output, errors):
        try:
            code = cli(shlex.split(command)[2:])
        except SystemExit as error:
            code = error.code if isinstance(error.code, int) else 1
        except Exception as error:  # noqa: BLE001
            return {
                "command": command,
                "exit": 1,
                "output": f"{type(error).__name__}: {error}"[:4000],
            }
    try:
        value = json.loads(output.getvalue())
    except ValueError:
        value = (output.getvalue().strip() or errors.getvalue().strip())[-4000:]
    return {"command": command, "exit": code or 0, "output": value}


def run_reads(commands):
    """Run a section's read recipes for the agent, exactly as written, so each costs no model turn."""
    on_done = _READ_PROGRESS.get()
    if len(commands) <= 1 or threading.Thread is not _REAL_THREAD:
        results = []
        for idx, command in enumerate(commands, start=1):
            results.append(_run_one_read(command))
            if on_done and idx < len(commands):
                on_done(idx)
        return results
    contexts = [contextvars.copy_context() for _ in commands]
    results = [None] * len(commands)
    with ThreadPoolExecutor(max_workers=min(len(commands), 4)) as pool:
        future_to_index = {
            pool.submit(ctx.run, _run_one_read, command): index
            for index, (ctx, command) in enumerate(zip(contexts, commands))
        }
        completed = 0
        for future in as_completed(future_to_index):
            results[future_to_index[future]] = future.result()
            completed += 1
            if on_done and completed < len(commands):
                on_done(completed)
    return results


def news_path(runtime, identifier):
    return context_path(runtime, identifier).with_name(identifier + ".news.json")


def shown_news(runtime, date):
    """Links the previous morning briefing showed; a rolling window would otherwise repeat them."""
    from goodmorning.news.news import canonical_url

    for source in sorted(
        (Path(runtime) / "daily").glob("????-??-??.gm.json"), reverse=True
    ):
        if source.name[:10] < date:
            try:
                document = native.validate(bounded_json(source, native.MAX_BYTES))
            except (ValueError, OSError):
                return set()  # An unreadable edition only allows repeats.
            return {
                canonical_url(url)
                for section in document["sections"]
                for block in section[1]
                if block[0] == "news"
                for row in block[2]
                for _, url in row[2]
            }
    return set()


def fresh_news(runtime, identifier, job, context, results):
    """Drop stories the previous morning showed, backfill selected up to DEFAULT_MAX_ITEMS
    from remaining eligible candidates, deduplicate life against all countries' selected
    stories, then record the categories left with picks for news_gaps."""
    from goodmorning.news import news_life
    from goodmorning.news.news import DEFAULT_MAX_ITEMS, canonical_url

    shown, filled = shown_news(runtime, job["date"]), set()
    for result, country in zip(results, context["news"]["countries"]):
        sections = (
            result["output"].get("sections")
            if result["exit"] == 0 and isinstance(result["output"], dict)
            else None
        )
        for name, value in (sections or {}).items():
            for key in ("selected", "more"):
                value[key] = [
                    story
                    for story in value[key]
                    if not shown
                    & {canonical_url(link["url"]) for link in story["links"]}
                ]
            if len(value["selected"]) < DEFAULT_MAX_ITEMS and value["more"]:
                remaining = []
                for story in value["more"]:
                    if (
                        len(value["selected"]) < DEFAULT_MAX_ITEMS
                        and story.get("eligible") is True
                    ):
                        value["selected"].append(story)
                    else:
                        remaining.append(story)
                value["more"] = remaining
            if value["selected"] and name != "life":
                filled.add(country if name == "national" else name)

    # Reconcile life against ALL countries' selected stories (including countries 2..N).
    non_life_selected = {
        news_life.dedupe_url(link["url"])
        for result in results
        if result["exit"] == 0 and isinstance(result["output"], dict)
        for name, value in (result["output"].get("sections") or {}).items()
        if name != "life"
        for story in value.get("selected", ())
        for link in story.get("links", ())
    }
    if non_life_selected:
        for result in results:
            if result["exit"] != 0 or not isinstance(result["output"], dict):
                continue
            life = (result["output"].get("sections") or {}).get("life")
            if not isinstance(life, dict):
                continue
            for key in ("selected", "more"):
                life[key] = [
                    story
                    for story in life.get(key, ())
                    if not non_life_selected
                    & {news_life.dedupe_url(link["url"]) for link in story["links"]}
                ]
            if len(life["selected"]) < DEFAULT_MAX_ITEMS and life["more"]:
                remaining = []
                for story in life["more"]:
                    if (
                        len(life["selected"]) < DEFAULT_MAX_ITEMS
                        and story.get("eligible") is True
                    ):
                        life["selected"].append(story)
                    else:
                        remaining.append(story)
                life["more"] = remaining

    atomic_text(news_path(runtime, identifier), json.dumps(sorted(filled)))


def news_gaps(runtime, identifier, context, section):
    """Categories this job's news read filled but the section leaves out."""
    path = news_path(runtime, identifier)
    if not path.exists():
        return []
    filled = set(json.loads(path.read_text()))
    present = set()
    for block in (
        section[1]
        if isinstance(section, list)
        and len(section) > 1
        and isinstance(section[1], list)
        else []
    ):
        if not (
            isinstance(block, list)
            and len(block) >= 3
            and block[0] == "news"
            and isinstance(block[1], str)
        ):
            continue
        if len(block) > 3 and isinstance(block[3], str) and block[3]:
            present.add(block[3].upper())
        elif is_life_category(block[1]):
            present.add("life")
        elif re.search(r"(?<![a-z])ai(?![a-z])|人工智能", block[1].casefold()):
            present.add("ai")
        else:
            present.add("major")
    return [
        name
        for name in ("ai", "major", *context["news"]["countries"])
        if name in filled and name not in present
    ]


def image_previews(runtime, job, context, checkpoint):
    if context.get("integration_policy", {}).get("publisher_images") is not True:
        # No fetch without consent. Name the disabled state so a future
        # all-placeholder briefing is offered as a choice, never silent.
        urls = native.news_urls(checkpoint["document"])
        if not urls:
            return None
        return {
            "cached": 0,
            "unavailable": len(urls),
            "disabled": True,
            "next": "Publisher previews are disabled by policy; keep honest placeholders and offer the choice separately.",
        }
    from goodmorning.news.news_cache import feed_images

    from .briefing_images import cache_previews

    urls = native.news_urls(checkpoint["document"])
    if not urls:
        return None
    try:
        hints = (
            feed_images(context["paths"]["cache"], urls)
            if context.get("paths", {}).get("cache")
            else {}
        )
    except (ValueError, sqlite3.Error):
        hints = {}  # The archive only adds a fallback; previews still work without it.
    try:
        entries = cache_previews(
            urls,
            Path(runtime) / "browser-images" / job["date"],
            Path(runtime) / "browser-images/objects",
            hints,
        )
        return {
            "cached": sum(entry["status"] == "cached" for entry in entries.values()),
            "unavailable": sum(
                entry["status"] == "unavailable" for entry in entries.values()
            ),
        }
    except (ValueError, OSError, ImportError, sqlite3.Error):
        return {
            "unavailable": True,
            "next": "Keep honest placeholders; preserve the image cache and inspect it separately.",
        }


def read_rows(runtime, job, tag, section):
    """Episode, deal and holding rows are code-owned: each must be a row their read returned, unchanged."""
    if tag == "anime":
        from goodmorning.anime import saved_rows

        kind, label = "episodes", "Episode"
    elif tag == "games":
        from goodmorning.games import saved_rows

        kind, label = "deals", "Deal"
    else:
        from goodmorning.stocks import saved_block, saved_rows

        kind, label = "holdings", "Holding"
    returned = saved_rows(runtime, job["date"])
    for value in (
        section[1] if len(section) > 1 and isinstance(section[1], list) else []
    ):
        if (
            isinstance(value, list)
            and value[:1] == [kind]
            and len(value) > 1
            and isinstance(value[1], list)
        ):
            if any(row not in returned for row in value[1]):
                raise ValueError(
                    f"{label} rows must be copied unchanged from the {tag} read; copy its block and publish again"
                )
            # Closed-market facts and the market overview travel after the rows and must survive the copy too.
            if (
                tag == "stocks"
                and value[2:] != (saved_block(runtime, job["date"]) or [])[2:]
            ):
                raise ValueError(
                    "Copy the stocks block whole, including the closed-market and market overview items after its rows, and publish again"
                )


def cover_previews(runtime, job, checkpoint):
    """Turning the section on asked for covers, so they are cached like publisher previews."""
    from .briefing_images import cache_previews

    urls = native.cover_urls(checkpoint["document"])
    if not urls:
        return None
    try:
        entries = cache_previews(
            urls,
            Path(runtime) / "browser-images" / job["date"],
            Path(runtime) / "browser-images/objects",
            direct=True,
        )
    except (ValueError, OSError, ImportError, sqlite3.Error):
        return {"unavailable": True}
    return {
        "cached": sum(entry["status"] == "cached" for entry in entries.values()),
        "unavailable": sum(
            entry["status"] == "unavailable" for entry in entries.values()
        ),
    }


def writing_rule(context, next_action):
    """Compact, localized source-meaning reminders at the point of authoring."""
    chinese = context.get("website_language") == "zh-CN"
    action = next_action["action"]
    tag = next_action.get("section", [""])[0]
    if action == "init" and not late_intro(context):
        return (
            "开场只说明即将回顾的内容，不要在获取数据前说已经整理完毕。"
            if chinese
            else "Opening describes what will be reviewed; do not claim collection is already complete."
        )
    if action == "finish":
        intro = ""
        if late_intro(context):
            intro = (
                ("标题" if context.get("workflow") == "gm" else "问候")
                + "和开场只写已发布章节里核实过的事；期限只认明确的到期日。"
                if chinese
                else ("Headline" if context.get("workflow") == "gm" else "Greeting")
                + " and opening state only facts from the published sections; a deadline needs an explicit due date. "
            )
        return intro + (
            "空日程只能说明没有已保存的约定，不能说“日程清空”、日子清闲、可以随意安排或时间充裕；其他章节有值得说的事时，标题不必提空日程。不要承诺来源恢复后自动更新，不推断空闲、就绪或未来完成。"
            if chinese
            else "An empty calendar means no saved appointments, not a clear schedule, quiet/free day or time to spare; when other published sections give something useful to highlight, the headline does not need to mention an empty calendar. Do not promise automatic updates after recovery, readiness or future completion."
        )
    if tag == "tasks":
        return (
            "动作行的日期是约定工作日，不是截止日期；只有明确的 due_date/due_at 才是期限。不要建议把明天的工作提前到今天。open 仅表示尚未完成，不能据此说已就绪或没有阻碍；也不能保证一个阻碍消失后即可完成。不要猜测哪项更轻松或需要多久。已确认的受阻原因保持原意，不得改写成“暂未推进”或“没有进展”；措辞整理不得改变其原意。"
            if chinese
            else "Action-row dates are agreed workdays, not deadlines; only explicit due_date/due_at establish a deadline. Do not suggest moving tomorrow's work into today. Open means unfinished; it does not establish readiness or absence of blockers. Resolving one blocker does not guarantee readiness/completion. Do not invent comparative ease or duration. A confirmed blocker reason keeps its exact meaning: never reword it as no progress, and any wording polish must preserve that meaning; blocked does not mean no progress."
        )
    if tag == "today":
        return (
            "只回顾该报告日明确反馈的结果。报告受阻不等于完全没做过工作；不要增加明天的建议，也不要断言数据到位后即可推进或完成。"
            if chinese
            else "Report only outcomes explicitly supplied for the reporting day. A blocker does not prove no work was done. Do not add tomorrow's advice or assert readiness/completion after a dependency arrives."
        )
    if tag == "schedule":
        if context.get("workflow") == "gm":
            return (
                "复制返回的代码生成块；晨间日程覆盖今天，以及读取结果中返回的更晚日期卡片（用户要求提前提醒的事项，称为“即将到来”）；不要自行加入其他未来约定；空日程使用返回的今日段落，不自行改写日期、星期或扩大范围。没有已保存的约定不能证明空闲、没有准备工作或没有冲突。公共假期和调休上班日的卡片不是约定：不要算进约定数量，也不要当作空闲的证明。不要另写文字总结日程。"
                if chinese
                else "Copy returned code-owned blocks. The morning schedule covers today plus any later cards the read returns (advance notices the user asked for; call them coming up); do not add other upcoming appointments. Use the returned empty-schedule paragraph without recalculating dates/weekdays or widening the range. No saved appointments does not establish free time, absence of preparation or absence of conflicts. Public-holiday and workday cards are not appointments: never count them as appointments or as proof of free time. Write no summary of your own."
            )
        return (
            "复制返回的代码生成块；晚间日程覆盖明天，以及读取结果中返回的更晚日期卡片（用户要求提前提醒的事项，称为“即将到来”）；不要自行加入其他更远日期的约定；空日程使用返回的明日段落，不自行改写日期、星期或扩大范围。没有已保存的约定不能证明空闲、没有准备工作或没有冲突。公共假期和调休上班日的卡片不是约定：不要算进约定数量，也不要当作空闲的证明。不要另写文字总结日程。"
            if chinese
            else "Copy returned code-owned blocks. The evening schedule covers tomorrow plus any later cards the read returns (advance notices the user asked for; call them coming up); do not add other later appointments. Use the returned empty-schedule paragraph without recalculating dates/weekdays or widening the range. No saved appointments does not establish free time, absence of preparation or absence of conflicts. Public-holiday and workday cards are not appointments: never count them as appointments or as proof of free time. Write no summary of your own."
        )
    if tag == "letter":
        return (
            "开头和结尾只能提到读取结果里有的事：完成的事项、习惯和灵感；下周的安排只能写在开头，并用自然的日期说法（如“12 月 31 日周四”），绝不写裸 ISO 日期（如“2026-12-31”）或数据库腔（如“出现在……”“记录在本周列表中”）。不要提到没完成的事、中断的习惯或空着的部分；不要编造进展、感受、空闲时间或精力，也不要承诺之后的事，包括你或你们之后会做什么；下周的安排是用户自己的安排。"
            if chinese
            else "The opening and sign-off may mention only what the read returned: finished items, habits and ideas; next week's plans only in the opening, written with warm human dates (e.g. 'Thursday, Dec 31', NEVER raw '2026-12-31' or database wording like 'appears on' / 'recorded in this week's lists'). Never mention unfinished work, broken or missing streaks or empty parts; never invent progress, feelings, free time or energy, or promise anything later, including what you, or you and the user together, will do; next week's plans stay the user's own."
        )
    if tag == "celebration":
        return (
            "祝福只针对 `celebrations` 列出的事；不写年龄、心情、计划、建议或承诺，不重复卡片上的数字或日期，不用“我们”。"
            if chinese
            else 'The wish celebrates only what `celebrations` lists. No ages, feelings, plans, advice or promises, no numbers or dates from the card, never "we".'
        )
    if tag == "stocks":
        return (
            "只写读取结果里有的股票和涨跌；不预测走势、不给买卖建议，也不承诺之后提醒。"
            if chinese
            else "Mention only stocks and moves the read returned. No forecasts, no buy or sell advice, no promise of later alerts."
        )
    if tag == "games":
        return (
            "只写读取结果里有的游戏和价格；不评价游戏、不猜之后会不会更便宜，也不劝买或承诺之后提醒。"
            if chinese
            else "Mention only games and prices the read returned. No reviews, no guessing whether prices will drop further, no urging to buy, no promise of later reminders."
        )
    if tag == "anime":
        return (
            "只写读取结果里有的剧集；不剧透、不猜剧情、不说在哪里看，也不承诺之后补上或提醒。"
            if chinese
            else "Mention only episodes the read returned. No spoilers or guessed plot, no where-to-watch, no promise of later updates or reminders."
        )
    if tag in ("weather", "news"):
        return (
            "来源不可用时，只说明本次无法获取相应日期的数据，不补写预测或报道，也不推断没有新闻、预警或风险。没有安排自动重试或后续更新；不能说“恢复后我再整理”“稍后补上”。只说明当前失败，不编造失败原因或恢复入口。"
            if chinese
            else "If the source is unavailable, report only that this edition could not obtain the requested dated data. Do not invent forecasts/stories or infer no news, warnings or risks. No automatic retry or later update is scheduled; do not promise to fill it in after recovery. Do not invent a failure cause or recovery route."
        )
    return None


def act(runtime, identifier, session, action, payload=None):
    directory, target, job, context = owned(runtime, identifier, session)
    with runtime_lock(directory, identifier + ".workflow.lock"):
        directory, target, job, context = owned(runtime, identifier, session)
        # A model turn ends when its call arrives; the last one before the next step is the call that advanced it.
        timed(runtime, identifier, "receive", action=action)
        checkpoint = load(target)
        if "replacement" in job:
            from .briefing_replacement import check

            check(runtime, job, checkpoint["document"] if checkpoint else None)
        if (
            not checkpoint
            and "replacement" not in job
            and native.source_path(runtime, job["date"], job["kind"]).exists()
        ):
            raise ValueError(
                "A saved edition already exists; stop and inspect its owning run, without fetching or rewriting"
            )
        reply_context = {
            "language": context.get("website_language", "en"),
            "tone": context.get("profile", {}).get("secretary_tone")
            or "warm and helpful",
        }
        if context.get("profile", {}).get("user_name"):
            reply_context["user_name"] = context["profile"]["user_name"]
        reply_context["instruction"] = (
            "所有可见文字，包括进度和提问，均用简体中文并遵循保存的语气；不要描述读取契约或检查格式。"
            if reply_context["language"] == "zh-CN"
            else "All visible text, including progress and questions, uses English and the saved tone; do not narrate reading contracts or format checks."
        )

        act_started = time.monotonic()

        def receipt(value):
            checkpoint = load(target)
            if checkpoint and "next_position" in value:
                value = {**value, "next_position": len(checkpoint["outcomes"])}
            next_action = next_step(runtime, identifier, session, context, checkpoint)
            if (
                next_action["action"] == "init"
                and not late_intro(context)
                or next_action["action"] == "finish"
                or next_action.get("section", [None])[0] == "letter"
            ):
                # Only the greeting, opening and letter sign-off may reflect what the secretary remembers about the user.
                from goodmorning.records.memory import context as memory

                try:
                    remembered = {
                        part: text
                        for part, text in memory(runtime).get("note", {}).items()
                        if text
                    }
                except (ValueError, OSError):
                    remembered = None
                if remembered:
                    next_action["memory"] = remembered
            if next_action.get("section", [None])[0] == "tasks":
                # The Tasks wording may borrow a project's name from memory, never its facts.
                from goodmorning.records.memory import context as memory

                try:
                    projects = {
                        entry["name"]: entry["note"]
                        for entry in memory(runtime).get("projects", [])
                        if entry["note"]
                    }
                except (ValueError, OSError):
                    projects = None
                if projects:
                    next_action["projects"] = projects
            if context.get("document_version") == 2:
                next_action["guide"] = briefing_guides.guide(
                    context,
                    next_action,
                    checkpoint["plan"] if checkpoint else default_plan(context),
                    runtime=runtime,
                    job=identifier,
                    session=session,
                )
                position, tag = (
                    next_action.get("position"),
                    next_action.get("section", [None])[0],
                )
                title = (
                    next_action["section"][1]
                    if next_action.get("section") and len(next_action["section"]) > 1
                    else ""
                )
                if next_action.get("read"):
                    if (
                        value.get("auto_published")
                        and tag in NETWORK_SECTIONS
                        and (time.monotonic() - act_started) >= AUTO_CHAIN_BUDGET_S
                    ):
                        # Stop chaining further network-backed reads in this single call so we stay well
                        # inside shell timeouts; leave `read` in `next` for the model's next turn.
                        next_action["guide"] += (
                            " 请先运行 `read` 中的命令，再按输出结果发布本章节。"
                            if context.get("website_language") == "zh-CN"
                            else " Run each command in `read` first, then publish using its output."
                        )
                    else:
                        reads = next_action.pop("read")
                        note(
                            runtime,
                            identifier,
                            "collect",
                            position=position,
                            section=tag,
                            done=0,
                            total=len(reads),
                        )
                        token = _READ_PROGRESS.set(
                            lambda done: note(
                                runtime,
                                identifier,
                                "collect",
                                position=position,
                                section=tag,
                                done=done,
                                total=len(reads),
                            )
                        )
                        try:
                            next_action["results"] = run_reads(reads)
                        finally:
                            _READ_PROGRESS.reset(token)
                        if tag == "weather":
                            save_weather_frame(
                                runtime, identifier, reads[0], next_action["results"]
                            )
                        if tag == "news":
                            fresh_news(
                                runtime,
                                identifier,
                                job,
                                context,
                                next_action["results"],
                            )
                        outcome, auto_section = auto_section_outcome(
                            runtime,
                            identifier,
                            context,
                            tag,
                            title,
                            next_action["results"],
                        )
                        if outcome == "skip":
                            return receipt(
                                {
                                    **value,
                                    **publish(
                                        runtime,
                                        identifier,
                                        skip=True,
                                        position=position,
                                    ),
                                }
                            )
                        if outcome == "publish":
                            updated = deepcopy(checkpoint["document"])
                            updated["sections"].append(auto_section)
                            try:
                                published_result = publish(
                                    runtime, identifier, updated, position=position
                                )
                            except ValueError as error:
                                if isinstance(error, ReplacementConflictError) or any(
                                    str(error).startswith(prefix)
                                    for prefix in _FATAL_PUBLISH_ERRORS
                                ):
                                    raise
                                # Fall back to the normal authoring receipt so the model can recover
                                # instead of trapping the job on a validation failure (e.g. >600-char title).
                                next_action["auto_publish_error"] = str(error)
                                published_result = None
                            if published_result is not None:
                                if tag in ("anime", "games"):
                                    pictures = native.cover_urls(updated)
                                    if pictures:
                                        note(
                                            runtime,
                                            identifier,
                                            "images",
                                            position=position + 1,
                                            total=len(pictures),
                                            pictures="covers",
                                        )
                                    covers = cover_previews(runtime, job, load(target))
                                    if covers is not None:
                                        published_result["images"] = covers
                                lang = context.get("website_language", "en")
                                auto_list = list(value.get("auto_published", []))
                                auto_list.append(
                                    {
                                        "section": tag,
                                        "title": title,
                                        "blocks": [
                                            compact_block(block, lang)
                                            for block in auto_section[1]
                                        ],
                                    }
                                )
                                return receipt(
                                    {
                                        **value,
                                        **published_result,
                                        "auto_published": auto_list,
                                    }
                                )
                if next_action["action"] == "finish" and checkpoint:
                    summaries = published_summaries(checkpoint["document"])
                    if summaries:
                        next_action["published_sections"] = summaries
                if next_action["action"] == "publish":
                    note(
                        runtime,
                        identifier,
                        "write",
                        position=position,
                        section=tag,
                        count=read_count(
                            runtime, job, tag, next_action.get("results", [])
                        ),
                    )
                elif not (next_action["action"] == "init" and late_intro(context)):
                    note(
                        runtime,
                        identifier,
                        "opening" if next_action["action"] == "init" else "closing",
                    )
            rule = writing_rule(context, next_action)
            if rule:
                next_action["writing"] = rule
            return {**value, "reply_context": reply_context, "next": next_action}

        if action == "prepare":
            # Preparation is saved once by the server, not reread by the agent.
            if (
                checkpoint is None
                and context.get("document_version") == 2
                and late_intro(context)
            ):
                selected = context.get("website_language", "en")
                publish(
                    runtime,
                    identifier,
                    {
                        "v": 2,
                        "greeting": "",
                        "opening": "",
                        "sections": [],
                        "lang": selected,
                    },
                    default_plan(context),
                )
                checkpoint = load(target)
            prepared = {
                k: v
                for k, v in context.items()
                if k
                not in ("form", "browser_answer", "awaiting", "feedback_completed_ids")
            }
            if context.get("feedback"):
                prepared["feedback"] = {**context["feedback"], "date": context["date"]}
                prepared["feedback_task_scope"] = (
                    "feedback_tasks are completion choices only, not all attribution candidates. Reports may concern future or undated actions; read the permitted Tasks lookup before offering named report choices."
                )
            if context.get("document_version") == 2:
                # Sources are reread per section. Do not invite reuse of stale/legacy plans.
                prepared.pop("items", None)
                prepared["daily"] = {
                    k: v
                    for k, v in context["daily"].items()
                    if k not in ("tasks", "tasks_total", "next_offset")
                }
                prepared["inbox"] = {"total": context.get("inbox", {}).get("total", 0)}
                if job["kind"] == "gm":
                    prepared.pop("feedback_tasks", None)
            if context.get("document_version") == 2:
                prepared["contract"] = briefing_guides.contract(context)
            return receipt(
                {
                    **prepared,
                    "job": identifier,
                    "session": session,
                    "next_position": len(checkpoint["outcomes"]) if checkpoint else 0,
                }
            )
        if action == "init":
            if late_intro(context):
                if not isinstance(payload, dict) or set(payload) - {"lang", "plan"}:
                    raise ValueError(
                        "Initialize with {}; the greeting and opening are written at finish"
                    )
                # Empty until finish; the preview shows a placeholder and the final save requires both.
                payload = {**payload, "greeting": "", "opening": ""}
            if (
                not isinstance(payload, dict)
                or not {"greeting", "opening"} <= payload.keys()
                or set(payload) - {"greeting", "opening", "lang", "plan"}
            ):
                raise ValueError(
                    "Initialize with greeting, opening, optional lang and plan"
                )
            selected = context.get("website_language", "en")
            if "lang" in payload and payload["lang"] != selected:
                raise ValueError("Use this job’s pinned website language")
            document = {
                "v": context.get("document_version", 1),
                "greeting": payload["greeting"],
                "opening": payload["opening"],
                "sections": [],
                "lang": selected,
            }
            expected = default_plan(context)
            if context.get("document_version") == 2 and checkpoint is None:
                if "plan" in payload and payload["plan"] != expected:
                    raise ValueError(
                        "Briefing plan order is fixed; use the default plan unchanged (gm Weather, News, Schedule, Tasks, Reminders; gn Today, Weather tomorrow, Schedule tomorrow, Tasks tomorrow, Reminders, then New episodes, Game sales and Stocks when on; either ends with the Weekly letter when one is due)"
                    )
                plan = expected
            else:
                plan = payload.get("plan", expected)
            if checkpoint:
                if checkpoint["plan"] != plan or {
                    k: v
                    for k, v in checkpoint["document"].items()
                    if k not in ("sections", "closing")
                } != {k: v for k, v in document.items() if k != "sections"}:
                    raise ValueError(
                        "An existing preview cannot be reinitialized differently"
                    )
                return receipt(
                    {
                        "resolved": len(checkpoint["outcomes"]),
                        "planned": len(plan),
                        "saved": False,
                    }
                )
            return receipt(publish(runtime, identifier, document, plan))
        if not checkpoint:
            raise ValueError("Initialize the preview first")
        document = deepcopy(checkpoint["document"])
        position = len(checkpoint["outcomes"])
        if action in ("publish", "skip"):
            if (
                action == "publish"
                and isinstance(payload, dict)
                and type(payload.get("position")) is int
                and 0
                <= payload["position"]
                <= min(position, len(checkpoint["plan"]) - 1)
                and checkpoint["plan"][payload["position"]][0] == "letter"
            ):
                payload = {
                    "position": payload["position"],
                    "section": letter_section(runtime, job, context, payload),
                }
            elif (
                action == "publish"
                and isinstance(payload, dict)
                and type(payload.get("position")) is int
                and 0
                <= payload["position"]
                <= min(position, len(checkpoint["plan"]) - 1)
                and checkpoint["plan"][payload["position"]][0] == "celebration"
            ):
                payload = {
                    "position": payload["position"],
                    "section": celebration_section(runtime, job, context, payload),
                }

            def misshapen(problem):
                # Show the receipt's own input so a wrong first publish recovers without reading source.
                expected = (
                    {"position": position}
                    if action == "skip"
                    else next_step(
                        runtime, identifier, session, context, checkpoint
                    ).get("input")
                )
                return ValueError(
                    f"{problem}. Send exactly this JSON shape, with your own blocks and note: "
                    + json.dumps(expected, ensure_ascii=False, separators=(",", ":"))
                )

            keys = {"position", "section"} if action == "publish" else {"position"}
            if not isinstance(payload, dict):
                raise misshapen("The input must be one JSON object")
            if set(payload) != keys:
                missing, extra = (
                    sorted(keys - set(payload)),
                    sorted(map(str, set(payload) - keys)),
                )
                problem = "; ".join(
                    ([f"The input is missing {', '.join(missing)}"] if missing else [])
                    + ([f"it has unexpected keys {', '.join(extra)}"] if extra else [])
                ) + (
                    "; blocks and note go inside the section array"
                    if action == "publish"
                    else ""
                )
                if (
                    action == "publish"
                    and "section" not in payload
                    and position < len(checkpoint["plan"])
                    and checkpoint["plan"][position][0] in ("tasks", "attention")
                ):
                    # Models tried {"position":N} or a skip key through publish; skipping is its own action.
                    step = next_step(runtime, identifier, session, context, checkpoint)
                    raise ValueError(
                        f"{problem}. To leave this section out, skip is a separate action: run "
                        + step["command"].removesuffix(" publish")
                        + " skip with input "
                        + json.dumps({"position": position}, separators=(",", ":"))
                        + ". Otherwise publish "
                        + json.dumps(
                            step["input"], ensure_ascii=False, separators=(",", ":")
                        )
                    )
                raise misshapen(problem)
            requested = payload["position"]
            if type(requested) is not int or requested < 0:
                raise ValueError("Invalid section position")
            section = payload.get("section")
            if (
                isinstance(section, list)
                and 2 <= len(section) < 4
                and requested < len(checkpoint["plan"])
                and section[0] == checkpoint["plan"][requested][0]
                and (
                    section[0] == "news"
                    or native.section_title(
                        section, job["date"], document.get("lang", "en")
                    )
                    != checkpoint["plan"][requested][1]
                )
            ):
                # Omitted titles fall back to generic/legacy labels (yesterday's date for news, or plain
                # Weather/Schedule/Tasks in evening editions), so keep the plan's explicit title.
                payload["section"] = (
                    section
                    + [""] * (3 - len(section))
                    + [checkpoint["plan"][requested][1]]
                )
            if (
                context.get("document_version") == 2
                and isinstance(payload.get("section"), list)
                and len(payload["section"]) > 2
            ):
                # The page shows no section notes, so one a model still writes is dropped, also before comparing a re-sent section.
                payload["section"] = [
                    *payload["section"][:2],
                    "",
                    *payload["section"][3:],
                ]
            if requested < position:
                outcome = checkpoint["outcomes"][requested]
                sections = iter(document["sections"])
                previous = [
                    next(sections) if value == "ready" else None
                    for value in checkpoint["outcomes"]
                ]
                cards = (
                    context.get("document_version") == 2
                    and checkpoint["plan"][requested][0] == "today"
                )
                if (action == "skip" and outcome == "skipped") or (
                    action == "publish"
                    and outcome == "ready"
                    and (
                        previous[requested]
                        in (
                            payload["section"],
                            with_weather_frame(
                                runtime,
                                identifier,
                                payload["section"],
                                context.get("website_language", "en"),
                            ),
                        )
                        or cards
                        and without_cards(previous[requested])
                        == without_cards(payload["section"])
                    )
                ):
                    return receipt(
                        {
                            "resolved": position,
                            "planned": len(checkpoint["plan"]),
                            "saved": False,
                            "reused": True,
                        }
                    )
                raise ValueError("Published sections cannot change")
            if requested != position or position == len(checkpoint["plan"]):
                raise ValueError("Publish only the next unresolved section")
            section = payload.get("section")
            if action == "publish" and checkpoint["plan"][position][0] not in (
                "letter",
                "celebration",
            ):
                if not isinstance(section, list) or not 2 <= len(section) <= 4:
                    raise misshapen(
                        "section must be an array [type, blocks, note, title]"
                    )
                if section[0] != checkpoint["plan"][position][0]:
                    raise misshapen(
                        f"section type is {json.dumps(section[0], ensure_ascii=False)}, but this position is "
                        + checkpoint["plan"][position][0]
                    )
                if not isinstance(section[1], list):
                    raise misshapen(
                        "blocks (the second item of section) must be a list of blocks"
                    )
            if action == "skip":
                if checkpoint["plan"][position][0] in (
                    "weather",
                    "news",
                    "schedule",
                    "today",
                    "tomorrow",
                    "anime",
                    "games",
                    "stocks",
                    "letter",
                    "celebration",
                ):
                    raise ValueError(
                        "Publish material unavailability; do not skip a required section"
                    )
                return receipt(
                    publish(runtime, identifier, skip=True, position=position)
                )
            if (
                checkpoint["plan"][position][0] == "news"
                and isinstance(payload["section"], list)
                and payload["section"][:1] == ["news"]
            ):
                missing = news_gaps(runtime, identifier, context, payload["section"])
                if missing:
                    labels = ", ".join(
                        {"ai": "AI", "major": "World"}.get(name, "National " + name)
                        for name in missing
                    )
                    raise ValueError(
                        "News leaves out "
                        + labels
                        + ", which the news read filled. Add one news block for each "
                        "(a national block ends with its country code), using the read's selected or more stories; "
                        "then publish again."
                    )
            if checkpoint["plan"][position][0] in (
                "anime",
                "games",
                "stocks",
            ) and isinstance(payload["section"], list):
                read_rows(
                    runtime, job, checkpoint["plan"][position][0], payload["section"]
                )
            section = payload["section"]
            if checkpoint["plan"][position][0] == "weather":
                section = with_weather_frame(
                    runtime, identifier, section, context.get("website_language", "en")
                )
            if (
                checkpoint["plan"][position][0] == "today"
                and context.get("document_version") == 2
            ):
                section = with_today_cards(
                    runtime, identifier, session, context, checkpoint, section
                )
            document["sections"].append(section)
            try:
                result = publish(runtime, identifier, document, position=position)
            except ValueError as error:
                if str(error).startswith("sections["):
                    raise misshapen(str(error)) from None
                raise
            pictures = (
                native.news_urls(document)
                if payload["section"][0] == "news"
                and context.get("integration_policy", {}).get("publisher_images")
                is True
                else native.cover_urls(document)
                if payload["section"][0] in ("anime", "games")
                else []
            )
            if pictures:
                note(
                    runtime,
                    identifier,
                    "images",
                    position=position + 1,
                    total=len(pictures),
                    pictures="stories" if payload["section"][0] == "news" else "covers",
                )
            if payload["section"][0] == "news":
                images = image_previews(runtime, job, context, load(target))
                if images is not None:
                    result["images"] = images
            if payload["section"][0] in ("anime", "games"):
                covers = cover_previews(runtime, job, load(target))
                if covers is not None:
                    result["images"] = covers
            return receipt(result)
        if action == "finish":
            if late_intro(context):
                if (
                    not isinstance(payload, dict)
                    or not {"greeting", "opening"} <= set(payload)
                    or set(payload) - {"greeting", "opening", "notes"}
                ):
                    raise ValueError(
                        'Finish with {"greeting":"…","opening":"…","notes":{}} (notes is optional); the page has no closing line'
                    )
                native.headline(
                    payload["greeting"],
                    document["lang"],
                    context.get("profile", {}).get("user_name"),
                )
                native.hello(payload["opening"], document["lang"])
                applied_notes = {}
                if "notes" in payload:
                    raw_notes = payload["notes"]
                    if not isinstance(raw_notes, dict):
                        raise ValueError(
                            "notes must be a JSON object mapping section tag to one short line"
                        )
                    for tag, note_text in raw_notes.items():
                        if not isinstance(tag, str) or not isinstance(note_text, str):
                            raise ValueError(
                                "notes entries must map string section tags to string comments"
                            )
                        cleaned = note_text.strip()
                        if cleaned:
                            native.section_note(cleaned, document["lang"], tag)
                            applied_notes[tag] = cleaned
                sections = document["sections"]
                if applied_notes:
                    updated = []
                    for section in sections:
                        if (
                            isinstance(section, list)
                            and len(section) >= 3
                            and section[0] in NOTE_SECTIONS
                            and section[0] in applied_notes
                            and not _is_failed_section(section)
                        ):
                            updated.append(
                                [*section[:2], applied_notes[section[0]], *section[3:]]
                            )
                        else:
                            updated.append(section)
                    sections = updated
                document.update(
                    greeting=payload["greeting"],
                    opening=payload["opening"],
                    sections=sections,
                )
                native.headline_facts(document)
            elif payload not in (None, {}):
                raise ValueError("Finish with {}; the page has no closing line")
            note(runtime, identifier, "save")
            source = native.source_path(runtime, job["date"], job["kind"])
            if source.exists() and "replacement" not in job:
                if native.parse(source.read_text()) != document:
                    raise ValueError(
                        "An existing saved edition does not match this job; preserve it"
                    )
            else:
                # An interrupted replacement may already have committed this exact document.
                try:
                    matches = (
                        source.exists() and native.parse(source.read_text()) == document
                    )
                except (ValueError, UnicodeError):
                    matches = False
                if not matches:
                    publish(runtime, identifier, document, position=position)
            require_final(
                runtime, identifier, job["date"], job["kind"], session, document
            )
            # Code assembles the cumulative draft; the model never re-emits its prefix.
            draft = directory / (identifier + ".draft.json")
            atomic_text(draft, native.encode(document))
            from goodmorning.records.state import main as save

            output = io.StringIO()
            with redirect_stdout(output):
                code = save(
                    [
                        "--secretary-dir",
                        str(runtime),
                        "--today",
                        job["date"],
                        "--mark-" + job["kind"],
                        "--session",
                        session,
                        "--browser-job",
                        identifier,
                        "--answer-file",
                        str(draft),
                        "--json",
                    ]
                )
            if code:
                raise ValueError(
                    "Final save was not confirmed: " + output.getvalue().strip()
                )
            draft.unlink()  # Only this confirmed job's temporary cumulative input.
            weather_frame_path(runtime, identifier).unlink(missing_ok=True)
            result = {
                "saved": True,
                "date": job["date"],
                "kind": job["kind"],
                "url": f"/d/{job['date']}/{job['kind']}",
                "reply_context": reply_context,
                "next": (
                    "保存已经核实，正文已在网页中。现在只交付链接：用保存的语气写简短的交付标签并附上这个相对链接。"
                    "不要再回顾任务、完成情况、受阻事项、日程或服务失败，不追加邀请。不要查找主机、继续读取、改写记录或确认新闻。"
                    if reply_context["language"] == "zh-CN"
                    else "Save is verified; the page already contains the briefing. Hand over the relative link with a brief delivery label in the saved tone. "
                    "Do not repeat tasks, completions, blockers, schedules or provider failures, or append an invitation. "
                    "No host lookup, further reads, record rewriting or news acknowledgement."
                ),
            }
            if job["kind"] == "gn" and "replacement" not in job:
                # The evening tidy catches what chats missed and patterns in the records; a regenerated edition replays no writes.
                from goodmorning.records import memory

                try:
                    remembered = memory.context(runtime)
                    if remembered["enabled"]:
                        result["memory"] = {
                            "revision": remembered["revision"],
                            "note": remembered["note"],
                            "projects": remembered["projects"],
                            "messages": memory.tidy(runtime),
                            "activity": memory.activity(runtime, job["date"]),
                        }
                        result["next"] = (
                            briefing_guides.text(context)["memory_tidy"].replace(
                                "RUNTIME", str(runtime)
                            )
                            + result["next"]
                        )
                except (ValueError, OSError):
                    pass
            return result
        raise ValueError("Unknown browser workflow action")


def decode_input(raw):
    def pairs(entries):
        value = {}
        for key, item in entries:
            if key in value:
                raise ValueError(
                    "Duplicate JSON object key; serialize one object with json.dumps"
                )
            value[key] = item
        return value

    try:
        return json.loads(
            raw,
            object_pairs_hook=pairs,
            parse_constant=lambda _: native.fail(
                "input", "non-finite numbers are not allowed"
            ),
        )
    except json.JSONDecodeError as error:
        raise ValueError(
            f"Invalid JSON at line {error.lineno}, column {error.colno}: {error.msg}. Serialize with json.dumps; do not hand-escape text."
        ) from None
    except (UnicodeError, RecursionError):
        raise ValueError("Input must be bounded UTF-8 JSON") from None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--secretary-dir")
    parser.add_argument("--job", required=True)
    parser.add_argument("--session", default=os.environ.get("OPENCODE_SESSION_ID"))
    parser.add_argument(
        "action", choices=("prepare", "init", "publish", "skip", "finish")
    )
    args = parser.parse_args()
    try:
        payload = None
        if args.action != "prepare":
            raw = sys.stdin.buffer.read(native.MAX_BYTES + 1)
            if len(raw) > native.MAX_BYTES:
                raise ValueError("Authoring input exceeds its size limit")
            payload = decode_input(raw)
        print(
            json.dumps(
                act(
                    secretary_path(args.secretary_dir),
                    args.job,
                    args.session,
                    args.action,
                    payload,
                ),
                ensure_ascii=False,
                separators=(",", ":"),
            )
        )
        return 0
    except (ValueError, OSError, KeyError, TypeError) as error:
        print(json.dumps({"error": "browser_workflow_unavailable", "next": str(error)}))
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
