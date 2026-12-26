#!/usr/bin/env python3
"""Reproducible "Before" UI baseline benchmark for GoodMorning (GitHub Issue #504).

Measures the current vanilla HTML/CSS/JS + Playwright + Android WebView stack:
  1. Web asset payload (`assets/web/`): raw, gzip-9, and brotli-11 sizes by category,
     actual browser-measured cold-load page bundles for `/gm` (saved briefing),
     `/schedule`, and `/chat`, plus WOFF2 -> TTF/OTF font conversion analysis.
  2. Backend HTML fragment rendering latency & CPU: `briefing_web.edition`,
     `briefing_web.preview_shell`, `briefing_document.render_block`,
     `schedule.snapshot` (week/day), `schedule.page`, and `schedule.compact` (JSON)
     over deterministic synthetic records (zero network or model calls).
  3. Playwright UI test suite baseline: wall-clock runtime and max single-process RSS
     of a representative offline subset of `tests/browser/` plus full suite inventory.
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
import re
import statistics
import subprocess
import sys
import tempfile
import time
import zipfile
from datetime import UTC, datetime
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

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

LIVE_BUNDLE_ROUTES = [
    ("briefing_gm", "/gm"),
    ("schedule", "/schedule"),
    ("chat", "/chat"),
]


def _display_path(path: Path) -> str:
    resolved = path.resolve()
    try:
        return str(resolved.relative_to(ROOT.resolve()))
    except ValueError:
        return str(path)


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


def measure_web_assets() -> tuple[dict[str, Any], dict[str, dict[str, Any]]]:
    files: list[dict[str, Any]] = []
    by_category: dict[str, dict[str, int]] = {}
    by_rel: dict[str, dict[str, Any]] = {}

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
        by_rel[rel_str] = entry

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

    # Evaluate WOFF2 -> TTF/OTF conversion for Rune bundling analysis
    font_eval: list[dict[str, Any]] = []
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
                "expansion_ratio_raw": round(ttf_sizes["raw"] / len(woff2_bytes), 2),
            }
        )
        tt.close()

    return (
        {
            "total": total,
            "by_category": by_category,
            "page_bundles": {},
            "font_woff2_vs_sfnt": font_eval,
            "files": files,
        },
        by_rel,
    )


def measure_browser_page_bundles(
    by_rel: dict[str, dict[str, Any]], skip: bool = False
) -> dict[str, Any]:
    """Records actual browser-fetched cold-load static assets for `/gm`, `/schedule`, `/chat`
    against a local synthetic `BriefingServer` loaded with `tests/browser/readme_demo.py::fixture`
    (a real saved morning briefing, not the empty waiting room).
    """
    if skip:
        return {"skipped": True}

    sys.path.insert(0, str(ROOT / "src"))
    sys.path.insert(0, str(ROOT / "tests"))
    sys.path.insert(0, str(ROOT / "tests" / "browser"))

    from playwright.sync_api import sync_playwright
    from readme_demo import NOW, fixture
    from support import MockChamber, returning_viewer, start_server

    from goodmorning.web.briefing_server import BrowserApp

    bundles: dict[str, Any] = {}
    with tempfile.TemporaryDirectory(prefix="gm-baseline-bundles-") as tmp:
        runtime = Path(tmp) / "runtime"
        runtime.mkdir()
        fixture(runtime)
        returning_viewer(runtime)
        app = BrowserApp(runtime=runtime, now=lambda: NOW, chamber=MockChamber(runtime))
        server = start_server(app)
        address = f"http://127.0.0.1:{server.server_port}"
        try:
            with sync_playwright() as pw:
                browser = pw.chromium.launch()
                try:
                    for key, route_path in LIVE_BUNDLE_ROUTES:
                        context = browser.new_context(
                            viewport={"width": 1440, "height": 900}
                        )
                        page = context.new_page()
                        page.clock.set_system_time(NOW)
                        fetched_assets: list[str] = []
                        seen_assets: set[str] = set()
                        html_sizes = {"raw": 0, "gzip": 0, "brotli": 0}
                        errors: list[str] = []

                        def on_response(resp, _route=route_path):
                            parsed = urlsplit(resp.url)
                            if not resp.url.startswith(address):
                                return
                            if resp.status >= 400:
                                errors.append(f"HTTP {resp.status} {parsed.path}")
                                return
                            rel = re.sub(
                                r"^/assets/[0-9a-f]{64}/", "", parsed.path
                            ).lstrip("/")
                            if parsed.path == _route and resp.status == 200:
                                body = resp.body()
                                html_sizes.update(compress_sizes(body))
                            elif rel in by_rel and rel not in seen_assets:
                                seen_assets.add(rel)
                                fetched_assets.append(rel)

                        page.on("response", on_response)
                        page.goto(address + route_path, wait_until="networkidle")
                        page.evaluate("document.fonts.ready")
                        page.wait_for_timeout(200)

                        if not fetched_assets:
                            errors.append(
                                f"Expected static assets on {route_path}, recorded 0"
                            )
                        if route_path == "/gm":
                            section_count = page.locator(".briefing-section h2").count()
                            if section_count < 1:
                                errors.append(
                                    "Expected saved briefing sections on /gm, found 0"
                                )

                        context.close()

                        core_assets = [
                            p
                            for p in fetched_assets
                            if by_rel[p]["category"] in {"js", "css", "data_json"}
                        ]
                        bundles[key] = {
                            "route": route_path,
                            "html": html_sizes,
                            "core_js_css_json": {
                                "count": len(core_assets),
                                "files": sorted(core_assets),
                                "raw": sum(by_rel[p]["raw"] for p in core_assets),
                                "gzip": sum(by_rel[p]["gzip"] for p in core_assets),
                                "brotli": sum(by_rel[p]["brotli"] for p in core_assets),
                            },
                            "all_static_assets": {
                                "count": len(fetched_assets),
                                "files": sorted(fetched_assets),
                                "raw": sum(by_rel[p]["raw"] for p in fetched_assets),
                                "gzip": sum(by_rel[p]["gzip"] for p in fetched_assets),
                                "brotli": sum(
                                    by_rel[p]["brotli"] for p in fetched_assets
                                ),
                            },
                            "errors": errors,
                        }
                finally:
                    browser.close()
        finally:
            server.shutdown()
            server.server_close()
    return bundles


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
    cmd: list[str], display_cmd: list[str], cwd: Path, env: dict[str, str] | None = None
) -> dict[str, Any]:
    t0 = time.monotonic()
    # `/usr/bin/time -f %M` reports max single-process RSS (wait4 ru_maxrss), NOT aggregate
    # multi-process memory across Chromium helper processes.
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
            "command": display_cmd,
            "returncode": proc.returncode,
            "wall_s": round(wall_s, 3),
            "max_single_process_rss_mb": round(peak_rss_kb / 1024.0, 2)
            if peak_rss_kb is not None
            else None,
            "stderr_tail": "\n".join(
                line
                for line in proc.stderr.splitlines()
                if not line.startswith("__MAXRSS_KB__=")
            )[-600:],
        }

    # Without `/usr/bin/time`, report `None` rather than a misleading process-lifetime
    # `RUSAGE_CHILDREN` high-water mark.
    proc = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True)
    wall_s = time.monotonic() - t0
    return {
        "command": display_cmd,
        "returncode": proc.returncode,
        "wall_s": round(wall_s, 3),
        "max_single_process_rss_mb": None,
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
        return {
            "inventory": inventory,
            "skipped": True,
            "runs": [],
            "missing_suites": [],
        }

    missing_suites = [rel for rel in suites if not (ROOT / rel).is_file()]
    runs = []
    total_wall = 0.0
    max_rss = 0.0
    for rel_suite in suites:
        suite_path = ROOT / rel_suite
        if not suite_path.is_file():
            continue
        res = _run_with_rusage(
            [sys.executable, str(suite_path)],
            ["python", rel_suite],
            cwd=ROOT,
        )
        res["suite"] = rel_suite
        runs.append(res)
        total_wall += res["wall_s"]
        if res["max_single_process_rss_mb"] is not None:
            max_rss = max(max_rss, res["max_single_process_rss_mb"])

    return {
        "inventory": inventory,
        "skipped": False,
        "missing_suites": missing_suites,
        "subset_count": len(runs),
        "subset_passed": sum(1 for r in runs if r["returncode"] == 0),
        "subset_total_wall_s": round(total_wall, 3),
        "subset_max_single_process_rss_mb": round(max_rss, 2) if max_rss > 0 else None,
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
        "path": _display_path(apk_path),
        "size_bytes": size,
        "size_kib": round(size / 1024.0, 2),
        "zip_breakdown": groups,
    }


def _find_jdk_with_javac(env: dict[str, str]) -> str | None:
    candidates: list[Path] = []
    if env.get("JAVA_HOME"):
        candidates.append(Path(env["JAVA_HOME"]))
    candidates.extend(
        [
            Path("/usr/lib/jvm/java-21-openjdk-amd64"),
            Path("/usr/lib/jvm/java-17-openjdk-amd64"),
            Path.home()
            / ".local"
            / "share"
            / "goodmorning-android"
            / "toolchain"
            / "jdk",
        ]
    )
    for cand in candidates:
        if (cand / "bin" / "javac").is_file():
            return str(cand)
    return None


def measure_android_apk(skip: bool = False) -> dict[str, Any]:
    if skip:
        return {"skipped": True}

    env = dict(os.environ)
    jdk = _find_jdk_with_javac(env)
    if jdk:
        env["JAVA_HOME"] = jdk
    default_sdk = Path.home() / "Android" / "Sdk"
    if not env.get("ANDROID_HOME") and default_sdk.is_dir():
        env["ANDROID_HOME"] = str(default_sdk)

    gradlew = ANDROID_DIR / "gradlew"
    if not gradlew.is_file():
        return {"returncode": 1, "error": "android/gradlew not found"}

    tasks = ["assembleDebug", "assembleRelease"]
    gradle_cmd = [str(gradlew), *tasks, "--no-daemon"]
    temp_home_ctx = None
    real_keystore = (
        Path.home() / ".local" / "share" / "goodmorning-android" / "release.keystore"
    )
    ephemeral_signing = False
    if not real_keystore.is_file():
        keytool = (
            Path(env["JAVA_HOME"]) / "bin" / "keytool" if env.get("JAVA_HOME") else None
        )
        if keytool and keytool.is_file():
            temp_home_ctx = tempfile.TemporaryDirectory(prefix="gm-apk-sign-")
            tmp_home = Path(temp_home_ctx.name)
            key_dir = tmp_home / ".local" / "share" / "goodmorning-android"
            key_dir.mkdir(parents=True, exist_ok=True)
            pw = "baseline-ephemeral-keystore"
            (key_dir / "keystore-password.txt").write_text(pw + "\n", encoding="utf-8")
            subprocess.run(
                [
                    str(keytool),
                    "-genkeypair",
                    "-v",
                    "-keystore",
                    str(key_dir / "release.keystore"),
                    "-alias",
                    "goodmorning",
                    "-keyalg",
                    "RSA",
                    "-keysize",
                    "2048",
                    "-validity",
                    "1",
                    "-storepass",
                    pw,
                    "-keypass",
                    pw,
                    "-dname",
                    "CN=GoodMorning Baseline, O=Benchmark",
                ],
                check=True,
                capture_output=True,
                text=True,
            )
            env.setdefault("GRADLE_USER_HOME", str(Path.home() / ".gradle"))
            gradle_cmd.append(f"-Duser.home={tmp_home}")
            ephemeral_signing = True

    try:
        t0 = time.monotonic()
        proc = subprocess.run(
            gradle_cmd,
            cwd=ANDROID_DIR,
            env=env,
            capture_output=True,
            text=True,
        )
        build_wall_s = round(time.monotonic() - t0, 3)
    finally:
        if temp_home_ctx is not None:
            temp_home_ctx.cleanup()

    out: dict[str, Any] = {
        "command": ["./gradlew", *tasks, "--no-daemon"],
        "ephemeral_release_signing": ephemeral_signing,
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
    missing_apks: list[str] = []
    if debug_apk.is_file():
        out["debug_apk"] = _inspect_apk(debug_apk)
    else:
        missing_apks.append(_display_path(debug_apk))
    if release_apk.is_file():
        out["release_apk"] = _inspect_apk(release_apk)
    else:
        missing_apks.append(_display_path(release_apk))
    if missing_apks:
        out["missing_apks"] = missing_apks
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
        "### Browser-Measured Cold-Load Page Bundles (Synthetic `readme_demo` Saved Briefing)"
    )
    lines.append("")
    bundles = assets.get("page_bundles", {})
    if bundles.get("skipped"):
        lines.append("- Skipped (`--skip-playwright`).")
    else:
        lines.append(
            "| Page | HTML (Brotli-11) | Core JS+CSS+JSON Files | Core Raw | Core Gzip-9 | Core Brotli-11 | All Static Assets (Brotli-11) |"
        )
        lines.append("|---|---:|---:|---:|---:|---:|---:|")
        for _name, b in bundles.items():
            core = b["core_js_css_json"]
            all_st = b["all_static_assets"]
            lines.append(
                f"| `{b['route']}` | {_fmt_kb(b['html']['brotli'])} | {core['count']} "
                f"| {_fmt_kb(core['raw'])} | {_fmt_kb(core['gzip'])} | {_fmt_kb(core['brotli'])} "
                f"| {_fmt_kb(all_st['brotli'])} ({all_st['count']} files) |"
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
        max_rss = pw.get("subset_max_single_process_rss_mb")
        rss_note = (
            f"**{max_rss} MiB** max single-process RSS"
            if max_rss is not None
            else "max single-process RSS n/a"
        )
        lines.append(
            f"- **Representative offline subset:** {pw['subset_passed']}/{pw['subset_count']} passed, "
            f"**{pw['subset_total_wall_s']:.2f} s** total wall time, {rss_note} "
            f"(`/usr/bin/time %M`, excluding aggregate Chromium multi-process memory)."
        )
        lines.append("")
        lines.append(
            "| Suite | Status | Wall Time (s) | Max Single-Process RSS (MiB) |"
        )
        lines.append("|---|---|---:|---:|")
        for r in pw["runs"]:
            st = "PASS" if r["returncode"] == 0 else f"FAIL ({r['returncode']})"
            rss = (
                f"{r['max_single_process_rss_mb']:.1f}"
                if r["max_single_process_rss_mb"] is not None
                else "n/a"
            )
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
        "# 1. Start local synthetic GoodMorning server with a real saved briefing (tests/browser/readme_demo.py):"
    )
    lines.append(
        "uv run --no-project --with 'Pillow>=10,<13' --with 'cryptography>=44' python -c \""
    )
    lines.append(
        "import sys, tempfile; from pathlib import Path; "
        "sys.path[:0] = ['src', 'tests', 'tests/browser']; "
        "from readme_demo import NOW, fixture; from support import MockChamber; "
        "from goodmorning.web.briefing_server import BrowserApp, serve_live; "
        "d = Path(tempfile.mkdtemp(prefix='gm-live-')); fixture(d); "
        "print('Serving saved briefing at http://127.0.0.1:18791/gm'); "
        "serve_live(BrowserApp(runtime=d, now=lambda: NOW, chamber=MockChamber(d)), 18791)"
    )
    lines.append('"')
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
        "--skip-playwright",
        action="store_true",
        help="Skip Playwright runs & live bundles",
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

    web_assets, by_rel = measure_web_assets()
    web_assets["page_bundles"] = measure_browser_page_bundles(
        by_rel, skip=args.skip_playwright
    )
    backend_rendering = measure_backend_rendering(iterations=args.iterations)
    playwright_baseline = measure_playwright_baseline(
        DEFAULT_PLAYWRIGHT_SUITES, skip=args.skip_playwright
    )
    android_apk = measure_android_apk(skip=args.skip_android)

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
        "web_assets": web_assets,
        "backend_rendering": backend_rendering,
        "playwright_baseline": playwright_baseline,
        "android_apk": android_apk,
    }

    args.json_out.parent.mkdir(parents=True, exist_ok=True)
    args.json_out.write_text(
        json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    args.md_out.parent.mkdir(parents=True, exist_ok=True)
    args.md_out.write_text(render_markdown(report), encoding="utf-8")
    print(f"Wrote {_display_path(args.json_out)} and {_display_path(args.md_out)}")

    failures: list[str] = []
    if not args.skip_playwright:
        for name, b in web_assets["page_bundles"].items():
            if isinstance(b, dict) and b.get("errors"):
                failures.append(f"bundle {name}: {b['errors']}")
        if playwright_baseline.get("missing_suites"):
            failures.append(
                f"missing Playwright suites: {playwright_baseline['missing_suites']}"
            )
        failed_pw = [
            r["suite"]
            for r in playwright_baseline.get("runs", [])
            if r["returncode"] != 0
        ]
        if failed_pw:
            failures.append(f"failed Playwright suites: {failed_pw}")
    if not args.skip_android:
        if android_apk.get("returncode") != 0:
            failures.append(
                f"Android Gradle build failed (rc={android_apk.get('returncode')})"
            )
        if android_apk.get("missing_apks"):
            failures.append(f"missing Android APKs: {android_apk['missing_apks']}")

    if failures:
        print("Baseline benchmark encountered failures:", file=sys.stderr)
        for msg in failures:
            print(f"  - {msg}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
