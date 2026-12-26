#!/usr/bin/env python3
"""Reproducible "Before" UI baseline benchmark for GoodMorning (GitHub Issue #504).

Measures the current vanilla HTML/CSS/JS + Playwright + Android WebView stack:
  1. Web asset payload (`assets/web/`): raw, gzip-9, and brotli-11 sizes by category
     and page bundle, plus WOFF2 -> TTF/OTF font conversion analysis.
  2. Backend HTML fragment rendering latency & CPU: `briefing_web.edition`,
     `briefing_web.preview_shell`, `briefing_document.render_block`,
     `schedule.snapshot` (week/day), `schedule.page`, and `schedule.compact` (JSON)
     over deterministic synthetic records (zero network or model calls).
  3. Playwright UI test suite baseline: wall-clock runtime and peak RSS of a
     representative offline subset of `tests/browser/` plus full suite inventory.
  4. Android WebView APK baseline: debug & release APK sizes and ZIP breakdown.

Run with `uv`:
  uv run --no-project \
    --with 'Pillow>=10,<13' \
    --with 'cryptography>=44' \
    --with 'fonttools[woff]' \
    --with 'brotli' \
    --with 'playwright' \
    python benchmarks/ui_baseline.py
"""

from __future__ import annotations

import argparse
import gzip
import io
import json
import os
import platform
import resource
import statistics
import subprocess
import sys
import tempfile
import time
import zipfile
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import brotli

ROOT = Path(__file__).resolve().parents[1]
ASSETS_WEB = ROOT / "assets" / "web"
TESTS_BROWSER = ROOT / "tests" / "browser"
ANDROID_DIR = ROOT / "android"

# Representative offline Playwright suites that spin up a local synthetic BriefingServer
# without hitting production hosts or external APIs.
DEFAULT_PLAYWRIGHT_SUITES = [
    "tests/browser/letters.py",
    "tests/browser/desk_icons.py",
    "tests/browser/weather_chart.py",
    "tests/browser/schedule.py",
]

# Core cold-load asset sets (excluding large optional scene PNGs / fonts loaded conditionally)
PAGE_BUNDLES = {
    "briefing_core_js_css_data": [
        "briefing.css",
        "briefing.js",
        "pixel.css",
        "language.js",
        "page-bar.js",
        "network.js",
        "scroll-rails.css",
        "scroll-rails.js",
        "update.css",
        "update.js",
        "quick-chat.css",
        "quick-chat.js",
        "markdown.js",
        "marked.js",
        "translations.json",
    ],
    "chat_core_js_css_data": [
        "briefing.css",
        "chat.css",
        "chat.js",
        "pixel.css",
        "language.js",
        "page-bar.js",
        "network.js",
        "scroll-rails.css",
        "scroll-rails.js",
        "update.css",
        "update.js",
        "markdown.js",
        "marked.js",
        "questions.js",
        "idea-cards.js",
        "translations.json",
    ],
    "schedule_core_js_css_data": [
        "briefing.css",
        "schedule.css",
        "schedule.js",
        "schedule-mode.js",
        "pixel.css",
        "language.js",
        "page-bar.js",
        "network.js",
        "update.css",
        "update.js",
        "quick-chat.css",
        "quick-chat.js",
        "translations.json",
    ],
}


def compress_sizes(data: bytes) -> dict[str, int]:
    return {
        "raw": len(data),
        "gzip": len(gzip.compress(data, compresslevel=9, mtime=0)),
        "brotli": len(brotli.compress(data, quality=11)),
    }


def classify_asset(rel: Path) -> str:
    parts = rel.parts
    suffix = rel.suffix.lower()
    if parts[0] == "fonts":
        return (
            "fonts"
            if suffix in {".woff2", ".woff", ".ttf", ".otf"}
            else "font_licenses"
        )
    if suffix == ".js":
        return "js"
    if suffix == ".css":
        return "css"
    if suffix == ".svg":
        return "media_svg"
    if suffix == ".webp":
        return "media_webp"
    if suffix == ".png":
        if "animated" in rel.name:
            return "media_apng"
        if parts[0] == "icons":
            return "media_png_icons"
        return "media_png_static"
    if suffix == ".json":
        return "data_json"
    return "html_manifest"


def measure_web_assets() -> dict[str, Any]:
    files: list[dict[str, Any]] = []
    by_category: dict[str, dict[str, int]] = {}
    by_rel: dict[str, dict[str, int]] = {}

    for path in sorted(ASSETS_WEB.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(ASSETS_WEB)
        rel_str = rel.as_posix()
        data = path.read_bytes()
        sizes = compress_sizes(data)
        cat = classify_asset(rel)
        entry: dict[str, Any] = {
            "path": rel_str,
            "category": cat,
            **sizes,
        }
        if cat == "media_apng":
            try:
                from PIL import Image

                with Image.open(io.BytesIO(data)) as im:
                    entry["dimensions"] = list(im.size)
                    entry["frames"] = getattr(im, "n_frames", 1)
                    entry["frame_duration_ms"] = im.info.get("duration")
            except Exception as exc:  # pragma: no cover - diagnostic fallback
                entry["apng_error"] = str(exc)

        files.append(entry)
        by_rel[rel_str] = sizes

        bucket = by_category.setdefault(
            cat, {"count": 0, "raw": 0, "gzip": 0, "brotli": 0}
        )
        bucket["count"] += 1
        bucket["raw"] += sizes["raw"]
        bucket["gzip"] += sizes["gzip"]
        bucket["brotli"] += sizes["brotli"]

    total = {
        "count": len(files),
        "raw": sum(f["raw"] for f in files),
        "gzip": sum(f["gzip"] for f in files),
        "brotli": sum(f["brotli"] for f in files),
    }

    bundles: dict[str, Any] = {}
    for bundle_name, rel_paths in PAGE_BUNDLES.items():
        present = [p for p in rel_paths if p in by_rel]
        missing = [p for p in rel_paths if p not in by_rel]
        bundles[bundle_name] = {
            "files": present,
            "missing": missing,
            "count": len(present),
            "raw": sum(by_rel[p]["raw"] for p in present),
            "gzip": sum(by_rel[p]["gzip"] for p in present),
            "brotli": sum(by_rel[p]["brotli"] for p in present),
        }

    # Evaluate WOFF2 -> TTF/OTF conversion for Rune bundling analysis
    font_eval: list[dict[str, Any]] = []
    try:
        from fontTools.ttLib import TTFont

        for font_path in sorted((ASSETS_WEB / "fonts").glob("*.woff2")):
            woff2_bytes = font_path.read_bytes()
            tt = TTFont(io.BytesIO(woff2_bytes))
            tt.flavor = None
            out = io.BytesIO()
            tt.save(out)
            ttf_bytes = out.getvalue()
            cmap = tt.getBestCmap() or {}
            cjk_count = sum(1 for cp in cmap if 0x4E00 <= cp <= 0x9FFF)
            ascii_count = sum(1 for cp in cmap if 0x20 <= cp <= 0x7E)
            name_rec = tt["name"].getDebugName(1) if "name" in tt else ""
            sfnt_ext = "otf" if tt.sfntVersion == "OTTO" else "ttf"
            ttf_sizes = compress_sizes(ttf_bytes)
            font_eval.append(
                {
                    "file": font_path.name,
                    "family": name_rec,
                    "decoded_format": sfnt_ext,
                    "glyph_count": len(tt.getGlyphOrder()),
                    "unicode_codepoints": len(cmap),
                    "ascii_glyphs": ascii_count,
                    "cjk_unified_glyphs": cjk_count,
                    "woff2_raw": len(woff2_bytes),
                    "decoded_raw": ttf_sizes["raw"],
                    "decoded_gzip": ttf_sizes["gzip"],
                    "decoded_brotli": ttf_sizes["brotli"],
                    "expansion_ratio_raw": round(
                        ttf_sizes["raw"] / len(woff2_bytes), 2
                    ),
                }
            )
            tt.close()
    except Exception as exc:
        font_eval.append({"error": str(exc)})

    return {
        "total": total,
        "by_category": by_category,
        "page_bundles": bundles,
        "font_woff2_vs_sfnt": font_eval,
        "files": files,
    }


def _percentile(sorted_vals: list[float], pct: float) -> float:
    if not sorted_vals:
        return 0.0
    k = (len(sorted_vals) - 1) * pct
    lo = int(k)
    hi = min(lo + 1, len(sorted_vals) - 1)
    frac = k - lo
    return sorted_vals[lo] + (sorted_vals[hi] - sorted_vals[lo]) * frac


def _output_size(res: Any) -> int:
    if isinstance(res, bytes):
        return len(res)
    if isinstance(res, str):
        return len(res.encode("utf-8"))
    return len(json.dumps(res).encode("utf-8"))


def _bench_fn(fn, warmup: int = 10, iterations: int = 100) -> dict[str, Any]:
    out_bytes = 0
    for _ in range(warmup):
        res = fn()
        out_bytes = _output_size(res)

    wall_ms: list[float] = []
    cpu_ms: list[float] = []
    for _ in range(iterations):
        t0 = time.perf_counter_ns()
        c0 = time.process_time_ns()
        res = fn()
        c1 = time.process_time_ns()
        t1 = time.perf_counter_ns()
        wall_ms.append((t1 - t0) / 1e6)
        cpu_ms.append((c1 - c0) / 1e6)
        out_bytes = _output_size(res)

    wall_sorted = sorted(wall_ms)
    cpu_sorted = sorted(cpu_ms)
    return {
        "iterations": iterations,
        "warmup": warmup,
        "output_bytes": out_bytes,
        "wall_ms": {
            "mean": round(statistics.mean(wall_ms), 4),
            "p50": round(_percentile(wall_sorted, 0.50), 4),
            "p95": round(_percentile(wall_sorted, 0.95), 4),
            "p99": round(_percentile(wall_sorted, 0.99), 4),
            "min": round(wall_sorted[0], 4),
            "max": round(wall_sorted[-1], 4),
        },
        "cpu_ms": {
            "mean": round(statistics.mean(cpu_ms), 4),
            "p50": round(_percentile(cpu_sorted, 0.50), 4),
            "p95": round(_percentile(cpu_sorted, 0.95), 4),
        },
    }


def measure_backend_rendering(iterations: int = 100) -> dict[str, Any]:
    sys.path.insert(0, str(ROOT / "src"))
    sys.path.insert(0, str(ROOT / "tests"))
    sys.path.insert(0, str(ROOT / "tests" / "browser"))

    from readme_demo import DAY, NOW, fixture

    from goodmorning.briefings import briefing_document, briefing_web
    from goodmorning.web import schedule as web_schedule
    from goodmorning.web.briefing_server import BrowserApp

    with tempfile.TemporaryDirectory(prefix="gm-baseline-") as tmp:
        runtime = Path(tmp) / "runtime"
        runtime.mkdir()
        fixture(runtime)

        raw_doc = briefing_document.source_path(runtime, DAY, "gm").read_text(
            encoding="utf-8"
        )
        document = briefing_document.parse(raw_doc)
        plan = [
            (section[0], briefing_document.section_title(section, DAY, "en"))
            for section in document["sections"]
        ]
        app = BrowserApp(runtime=runtime, now=lambda: NOW)

        def render_all_blocks() -> str:
            parts = []
            for section in document["sections"]:
                for blk in section[1]:
                    parts.append(
                        briefing_document.render_block(blk, {}, briefing_date=DAY)
                    )
            return "".join(parts)

        results = {
            "fixture": {
                "source": "tests/browser/readme_demo.py::fixture",
                "day": DAY,
                "section_count": len(document["sections"]),
                "document_json_bytes": len(raw_doc.encode("utf-8")),
            },
            "briefing_web_edition_html": _bench_fn(
                lambda: briefing_web.edition(
                    document, DAY, "gm", {"gm", "gn"}, images={}
                ),
                iterations=iterations,
            ),
            "briefing_web_preview_shell_html": _bench_fn(
                lambda: briefing_web.preview_shell(plan, ui_titles=False, kind="gm"),
                iterations=iterations,
            ),
            "briefing_document_render_blocks_html": _bench_fn(
                render_all_blocks,
                iterations=iterations,
            ),
            "schedule_snapshot_week_html": _bench_fn(
                lambda: web_schedule.snapshot(app, 0, mode="week")["view"],
                iterations=iterations,
            ),
            "schedule_snapshot_day_html": _bench_fn(
                lambda: web_schedule.snapshot(app, 0, mode="day")["view"],
                iterations=iterations,
            ),
            "schedule_page_week_html": _bench_fn(
                lambda: web_schedule.page(app, 0, mode="week"),
                iterations=iterations,
            ),
            "schedule_compact_json": _bench_fn(
                lambda: web_schedule.compact(app),
                iterations=iterations,
            ),
        }
        return results


def _run_with_rusage(
    cmd: list[str], cwd: Path, env: dict[str, str] | None = None
) -> dict[str, Any]:
    t0 = time.monotonic()
    # Use /usr/bin/time -v if available so we capture exact peak RSS of the subprocess tree.
    time_bin = Path("/usr/bin/time")
    if time_bin.is_file():
        proc = subprocess.run(
            [str(time_bin), "-f", "__MAXRSS_KB__=%M", *cmd],
            cwd=cwd,
            env=env,
            capture_output=True,
            text=True,
        )
        wall_s = time.monotonic() - t0
        peak_rss_kb = None
        for line in proc.stderr.splitlines():
            if line.startswith("__MAXRSS_KB__="):
                try:
                    peak_rss_kb = int(line.split("=", 1)[1].strip())
                except ValueError:
                    pass
        return {
            "command": cmd,
            "returncode": proc.returncode,
            "wall_s": round(wall_s, 3),
            "peak_rss_mb": round(peak_rss_kb / 1024.0, 2)
            if peak_rss_kb is not None
            else None,
            "stderr_tail": "\n".join(
                l
                for l in proc.stderr.splitlines()
                if not l.startswith("__MAXRSS_KB__=")
            )[-600:],
        }

    before = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    proc = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True)
    wall_s = time.monotonic() - t0
    after = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    return {
        "command": cmd,
        "returncode": proc.returncode,
        "wall_s": round(wall_s, 3),
        "peak_rss_mb": round(max(before, after) / 1024.0, 2),
        "stderr_tail": proc.stderr[-600:],
    }


def measure_playwright_baseline(
    suites: list[str], skip: bool = False
) -> dict[str, Any]:
    all_browser_files = sorted(TESTS_BROWSER.glob("*.py"))
    total_loc = sum(
        len(p.read_text(encoding="utf-8").splitlines()) for p in all_browser_files
    )
    inventory = {
        "suite_file_count": len(all_browser_files),
        "total_lines": total_loc,
        "total_bytes": sum(p.stat().st_size for p in all_browser_files),
    }
    if skip:
        return {"inventory": inventory, "skipped": True, "runs": []}

    runs = []
    total_wall = 0.0
    max_rss = 0.0
    for rel_suite in suites:
        suite_path = ROOT / rel_suite
        if not suite_path.is_file():
            continue
        res = _run_with_rusage([sys.executable, str(suite_path)], cwd=ROOT)
        res["suite"] = rel_suite
        runs.append(res)
        total_wall += res["wall_s"]
        if res["peak_rss_mb"] is not None:
            max_rss = max(max_rss, res["peak_rss_mb"])

    return {
        "inventory": inventory,
        "skipped": False,
        "subset_count": len(runs),
        "subset_passed": sum(1 for r in runs if r["returncode"] == 0),
        "subset_total_wall_s": round(total_wall, 3),
        "subset_peak_rss_mb": round(max_rss, 2) if max_rss > 0 else None,
        "runs": runs,
    }


def _inspect_apk(apk_path: Path) -> dict[str, Any]:
    size = apk_path.stat().st_size
    groups: dict[str, dict[str, int]] = {}
    with zipfile.ZipFile(apk_path, "r") as zf:
        for info in zf.infolist():
            name = info.filename
            if name.endswith(".dex"):
                cat = "dex"
            elif name == "resources.arsc":
                cat = "resources_arsc"
            elif name.startswith("res/"):
                cat = "res"
            elif name.startswith("lib/"):
                cat = "native_libs"
            elif name.startswith("assets/"):
                cat = "assets"
            elif name.startswith("META-INF/"):
                cat = "meta_inf"
            else:
                cat = "other"
            g = groups.setdefault(
                cat, {"entries": 0, "compressed": 0, "uncompressed": 0}
            )
            g["entries"] += 1
            g["compressed"] += info.compress_size
            g["uncompressed"] += info.file_size
    return {
        "path": str(apk_path.relative_to(ROOT)),
        "size_bytes": size,
        "size_kib": round(size / 1024.0, 2),
        "zip_breakdown": groups,
    }


def measure_android_apk(skip: bool = False) -> dict[str, Any]:
    if skip:
        return {"skipped": True}

    env = dict(os.environ)
    default_jdk = (
        Path.home() / ".local" / "share" / "goodmorning-android" / "toolchain" / "jdk"
    )
    if not env.get("JAVA_HOME") and (default_jdk / "bin" / "javac").is_file():
        env["JAVA_HOME"] = str(default_jdk)
    default_sdk = Path.home() / "Android" / "Sdk"
    if not env.get("ANDROID_HOME") and default_sdk.is_dir():
        env["ANDROID_HOME"] = str(default_sdk)

    gradlew = ANDROID_DIR / "gradlew"
    if not gradlew.is_file():
        return {"error": "android/gradlew not found"}

    tasks = ["assembleDebug", "assembleRelease"]
    t0 = time.monotonic()
    proc = subprocess.run(
        [str(gradlew), *tasks, "--no-daemon"],
        cwd=ANDROID_DIR,
        env=env,
        capture_output=True,
        text=True,
    )
    build_wall_s = round(time.monotonic() - t0, 3)

    out: dict[str, Any] = {
        "command": ["./gradlew", *tasks, "--no-daemon"],
        "java_home": env.get("JAVA_HOME", ""),
        "android_home": env.get("ANDROID_HOME", ""),
        "returncode": proc.returncode,
        "build_wall_s": build_wall_s,
    }
    if proc.returncode != 0:
        out["stderr_tail"] = proc.stderr[-800:]
        out["stdout_tail"] = proc.stdout[-800:]
        return out

    debug_apk = (
        ANDROID_DIR / "app" / "build" / "outputs" / "apk" / "debug" / "app-debug.apk"
    )
    release_apk = (
        ANDROID_DIR
        / "app"
        / "build"
        / "outputs"
        / "apk"
        / "release"
        / "app-release.apk"
    )
    if debug_apk.is_file():
        out["debug_apk"] = _inspect_apk(debug_apk)
    if release_apk.is_file():
        out["release_apk"] = _inspect_apk(release_apk)
    return out


def _fmt_kb(n: int) -> str:
    return f"{n / 1024:.1f} KiB"


def render_markdown(report: dict[str, Any]) -> str:
    lines: list[str] = []
    meta = report["meta"]
    lines.append('# GoodMorning UI Migration — Phase 0 "Before" Baseline Report')
    lines.append("")
    lines.append("- **Issue:** #504 (Migrate UI to Rust + Rune everywhere appropriate)")
    lines.append(f"- **Git commit:** `{meta['git_head']}`")
    lines.append(f"- **Measured at (UTC):** `{meta['timestamp_utc']}`")
    lines.append(
        f"- **Host:** `{meta['platform']}` (`Python {meta['python_version']}`, `{meta['cpu_count']}` CPUs)"
    )
    lines.append(f"- **Reproduce:** `{meta['reproduce_command']}`")
    lines.append("")

    # 1. Web asset payload
    assets = report["web_assets"]
    lines.append("## 1. Web Asset Payload (`assets/web/`)")
    lines.append("")
    lines.append("| Category | Files | Raw | Gzip-9 | Brotli-11 |")
    lines.append("|---|---:|---:|---:|---:|")
    for cat in sorted(assets["by_category"]):
        b = assets["by_category"][cat]
        lines.append(
            f"| `{cat}` | {b['count']} | {_fmt_kb(b['raw'])} ({b['raw']:,} B) "
            f"| {_fmt_kb(b['gzip'])} | {_fmt_kb(b['brotli'])} |"
        )
    tot = assets["total"]
    lines.append(
        f"| **Total (`assets/web/`)** | **{tot['count']}** | **{_fmt_kb(tot['raw'])} ({tot['raw']:,} B)** "
        f"| **{_fmt_kb(tot['gzip'])}** | **{_fmt_kb(tot['brotli'])}** |"
    )
    lines.append("")

    lines.append(
        "### Core Page Asset Bundles (JS + CSS + `translations.json`, excluding scenes/fonts)"
    )
    lines.append("")
    lines.append("| Bundle | Files | Raw | Gzip-9 | Brotli-11 |")
    lines.append("|---|---:|---:|---:|---:|")
    for name, b in assets["page_bundles"].items():
        lines.append(
            f"| `{name}` | {b['count']} | {_fmt_kb(b['raw'])} | {_fmt_kb(b['gzip'])} | {_fmt_kb(b['brotli'])} |"
        )
    lines.append("")

    lines.append("### Key Media Highlights (APNG Desk Scenes, WebP, Scene SVGs)")
    lines.append("")
    lines.append("| Asset | Category | Raw | Gzip-9 | Brotli-11 | Notes |")
    lines.append("|---|---|---:|---:|---:|---|")
    for f in assets["files"]:
        if f["category"] in {"media_apng", "media_webp"} or (
            f["category"] == "media_svg" and f["raw"] >= 4000
        ):
            note = ""
            if "frames" in f:
                dims = f.get("dimensions", [0, 0])
                note = f"{dims[0]}×{dims[1]}, {f['frames']} frames @ {f.get('frame_duration_ms')} ms"
            lines.append(
                f"| `{f['path']}` | `{f['category']}` | {_fmt_kb(f['raw'])} "
                f"| {_fmt_kb(f['gzip'])} | {_fmt_kb(f['brotli'])} | {note} |"
            )
    lines.append("")

    lines.append("### Font Payload & WOFF2 → TTF/OTF Evaluation (for Rune Bundling)")
    lines.append("")
    lines.append(
        "| Font (`assets/web/fonts/`) | Family | Glyphs | CJK (U+4E00–9FFF) | WOFF2 Raw | Decoded SFNT Raw | Decoded Gzip-9 | Decoded Brotli-11 | Expansion |"
    )
    lines.append("|---|---|---:|---:|---:|---:|---:|---:|---:|")
    for fe in assets["font_woff2_vs_sfnt"]:
        if "error" in fe:
            lines.append(f"| error | {fe['error']} | - | - | - | - | - | - | - |")
            continue
        lines.append(
            f"| `{fe['file']}` | {fe['family']} | {fe['glyph_count']:,} | {fe['cjk_unified_glyphs']:,} "
            f"| {_fmt_kb(fe['woff2_raw'])} | {_fmt_kb(fe['decoded_raw'])} ({fe['decoded_format']}) "
            f"| {_fmt_kb(fe['decoded_gzip'])} | {_fmt_kb(fe['decoded_brotli'])} | {fe['expansion_ratio_raw']}× |"
        )
    lines.append("")

    # 2. Backend rendering
    be = report["backend_rendering"]
    lines.append("## 2. Backend HTML Fragment Rendering Latency & CPU")
    lines.append("")
    fx = be["fixture"]
    lines.append(
        f"Deterministic synthetic fixture: `{fx['source']}` (day `{fx['day']}`, "
        f"{fx['section_count']} sections, `{fx['document_json_bytes']:,}` B document JSON, "
        f"10 warmup + {be['briefing_web_edition_html']['iterations']} measured iterations)."
    )
    lines.append("")
    lines.append(
        "| Operation | Output Bytes | Mean Wall (ms) | p50 Wall (ms) | p95 Wall (ms) | p99 Wall (ms) | Mean CPU (ms) |"
    )
    lines.append("|---|---:|---:|---:|---:|---:|---:|")
    for key in [
        "briefing_web_edition_html",
        "briefing_web_preview_shell_html",
        "briefing_document_render_blocks_html",
        "schedule_snapshot_week_html",
        "schedule_snapshot_day_html",
        "schedule_page_week_html",
        "schedule_compact_json",
    ]:
        r = be[key]
        w = r["wall_ms"]
        c = r["cpu_ms"]
        lines.append(
            f"| `{key}` | {r['output_bytes']:,} | {w['mean']:.3f} | {w['p50']:.3f} "
            f"| {w['p95']:.3f} | {w['p99']:.3f} | {c['mean']:.3f} |"
        )
    lines.append("")

    # 3. Playwright baseline
    pw = report["playwright_baseline"]
    inv = pw["inventory"]
    lines.append("## 3. Playwright UI Test Suite Baseline (`tests/browser/`)")
    lines.append("")
    lines.append(
        f"- **Full suite inventory:** {inv['suite_file_count']} files, "
        f"{inv['total_lines']:,} lines ({_fmt_kb(inv['total_bytes'])})."
    )
    if pw.get("skipped"):
        lines.append("- **Subset run:** skipped (`--skip-playwright`).")
    else:
        lines.append(
            f"- **Representative offline subset:** {pw['subset_passed']}/{pw['subset_count']} passed, "
            f"**{pw['subset_total_wall_s']:.2f} s** total wall time, "
            f"**{pw['subset_peak_rss_mb']} MiB** peak child RSS."
        )
        lines.append("")
        lines.append("| Suite | Status | Wall Time (s) | Peak RSS (MiB) |")
        lines.append("|---|---|---:|---:|")
        for r in pw["runs"]:
            st = "PASS" if r["returncode"] == 0 else f"FAIL ({r['returncode']})"
            rss = f"{r['peak_rss_mb']:.1f}" if r["peak_rss_mb"] is not None else "n/a"
            lines.append(f"| `{r['suite']}` | {st} | {r['wall_s']:.2f} | {rss} |")
    lines.append("")

    # 4. Android APK baseline
    apk = report["android_apk"]
    lines.append("## 4. Android WebView APK Baseline (`android/`)")
    lines.append("")
    if apk.get("skipped"):
        lines.append("- Skipped (`--skip-android`).")
    elif apk.get("returncode") != 0:
        lines.append(
            f"- Build failed (exit {apk.get('returncode')}): `{apk.get('stderr_tail', '').strip()}`"
        )
    else:
        lines.append(
            f"- **Gradle build time (`assembleDebug assembleRelease --no-daemon`):** {apk['build_wall_s']:.2f} s"
        )
        lines.append("")
        lines.append(
            "| Variant | APK Path | Size | DEX (compressed) | Resources (`res/` + `.arsc`) | Native Libs |"
        )
        lines.append("|---|---|---:|---:|---:|---:|")
        for label, key in [
            ("Debug", "debug_apk"),
            ("Release (R8 + shrink)", "release_apk"),
        ]:
            info = apk.get(key)
            if not info:
                continue
            bd = info["zip_breakdown"]
            dex_c = bd.get("dex", {}).get("compressed", 0)
            res_c = bd.get("res", {}).get("compressed", 0) + bd.get(
                "resources_arsc", {}
            ).get("compressed", 0)
            lib_c = bd.get("native_libs", {}).get("compressed", 0)
            lines.append(
                f"| {label} | `{info['path']}` | **{_fmt_kb(info['size_bytes'])}** ({info['size_bytes']:,} B) "
                f"| {_fmt_kb(dex_c)} | {_fmt_kb(res_c)} | {_fmt_kb(lib_c)} |"
            )
    lines.append("")

    # 5. Live browser & real device harnesses
    lines.append("## 5. Live Browser & Real Device Measurement Harnesses")
    lines.append("")
    lines.append(
        "Metrics that depend on a live GPU, browser compositor, or physical Android phone cannot be "
        "captured accurately in a headless container. Use these reproducible commands on a live machine/device "
        "before and after Phase 6:"
    )
    lines.append("")
    lines.append(
        "### Browser (WebGPU vs. CPU Fallback, TTFP/TTI, Tab RAM, Frame Pacing)"
    )
    lines.append("```bash")
    lines.append(
        "# 1. Start local synthetic GoodMorning server (vanilla HTML/JS baseline):"
    )
    lines.append(
        "uv run --no-project --with 'Pillow>=10,<13' --with 'cryptography>=44' \\"
    )
    lines.append("  python tests/browser/schedule.py --preview --port 18791")
    lines.append("")
    lines.append(
        "# 2. Measure cold/warm TTFP, TTI, JS heap, and 10s scroll/APNG frame pacing in Chromium:"
    )
    lines.append(
        "#    Compare default (WebGPU) vs CPU fallback (window.RUNE_CPU_FIRST = 'only' for Rune WASM):"
    )
    lines.append(
        "chromium --enable-precise-memory-info --js-flags='--expose-gc' http://127.0.0.1:18791/gm"
    )
    lines.append(
        "#    In DevTools Console / Performance panel: record 10s idle + 10s continuous scroll;"
    )
    lines.append(
        "#    read performance.getEntriesByType('paint'), performance.memory.usedJSHeapSize,"
    )
    lines.append("#    and Chrome Task Manager tab footprint + GPU process memory.")
    lines.append("```")
    lines.append("")
    lines.append(
        "### Android Device (`WebActivity` WebView vs. Native Rune `RuneActivity`)"
    )
    lines.append("```bash")
    lines.append(
        "# 1. Cold start time to interactive frame (repeat 5x, take median TotalTime/WaitTime):"
    )
    lines.append("adb shell am force-stop me.love765.goodmorning")
    lines.append("adb shell am start -W -n me.love765.goodmorning/.Launcher")
    lines.append("")
    lines.append(
        "# 2. Memory (Total PSS, Java Heap, Native Heap, Graphics/EGL, WebView Private Dirty):"
    )
    lines.append("adb shell dumpsys meminfo me.love765.goodmorning")
    lines.append("")
    lines.append(
        "# 3. Frame pacing & jank while scrolling Briefing + Schedule (p50/p90/p95/p99 frame time):"
    )
    lines.append("adb shell dumpsys gfxinfo me.love765.goodmorning reset")
    lines.append("#    <scroll for 15s on device>")
    lines.append("adb shell dumpsys gfxinfo me.love765.goodmorning framestats")
    lines.append("")
    lines.append(
        "# 4. Idle CPU & battery drain (10 min idle on Briefing/Chat with 54-frame APNG):"
    )
    lines.append("adb shell dumpsys batterystats --reset")
    lines.append("#    <wait 10 min with screen on>")
    lines.append("adb shell dumpsys batterystats me.love765.goodmorning | head -n 60")
    lines.append("```")
    lines.append("")
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--json-out",
        type=Path,
        default=ROOT / "benchmarks" / "baseline-before.json",
        help="Path to write JSON baseline report",
    )
    parser.add_argument(
        "--md-out",
        type=Path,
        default=ROOT / "benchmarks" / "baseline-before.md",
        help="Path to write Markdown baseline report",
    )
    parser.add_argument(
        "--iterations",
        type=int,
        default=100,
        help="Measured iterations per backend HTML render operation",
    )
    parser.add_argument(
        "--skip-playwright", action="store_true", help="Skip Playwright subset run"
    )
    parser.add_argument(
        "--skip-android", action="store_true", help="Skip Android Gradle APK build"
    )
    args = parser.parse_args()

    git_head = subprocess.run(
        ["git", "rev-parse", "--short", "HEAD"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()

    report: dict[str, Any] = {
        "meta": {
            "git_head": git_head,
            "timestamp_utc": datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "platform": platform.platform(),
            "python_version": platform.python_version(),
            "cpu_count": os.cpu_count(),
            "reproduce_command": (
                "uv run --no-project --with 'Pillow>=10,<13' --with 'cryptography>=44' "
                "--with 'fonttools[woff]' --with 'brotli' --with 'playwright' "
                "python benchmarks/ui_baseline.py"
            ),
        },
        "web_assets": measure_web_assets(),
        "backend_rendering": measure_backend_rendering(iterations=args.iterations),
        "playwright_baseline": measure_playwright_baseline(
            DEFAULT_PLAYWRIGHT_SUITES, skip=args.skip_playwright
        ),
        "android_apk": measure_android_apk(skip=args.skip_android),
    }

    args.json_out.parent.mkdir(parents=True, exist_ok=True)
    args.json_out.write_text(
        json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    args.md_out.write_text(render_markdown(report), encoding="utf-8")
    print(
        f"Wrote {args.json_out.relative_to(ROOT)} and {args.md_out.relative_to(ROOT)}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
