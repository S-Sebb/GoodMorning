# GoodMorning UI Migration — Phase 0 "Before" Baseline Report

- **Issue:** #504 (Migrate UI to Rust + Rune everywhere appropriate)
- **Git commit:** `26001e2`
- **Measured at (UTC):** `2026-12-26T12:49:59Z`
- **Host:** `Linux-7.0.0-43-generic-x86_64-with-glibc2.43` (`Python 3.14.4`, `96` CPUs)
- **Reproduce:** `uv run --no-project --with 'Pillow>=10,<13' --with 'cryptography>=44' --with 'fonttools[woff]' --with 'brotli' --with 'playwright' python benchmarks/ui_baseline.py`

## 1. Web Asset Payload (`assets/web/`)

| Category | Files | Raw | Gzip-9 | Brotli-11 |
|---|---:|---:|---:|---:|
| `css` | 13 | 304.7 KiB (311,974 B) | 68.1 KiB | 57.0 KiB |
| `data_json` | 3 | 235.8 KiB (241,497 B) | 74.0 KiB | 60.9 KiB |
| `font_licenses` | 2 | 32.0 KiB (32,779 B) | 5.3 KiB | 3.7 KiB |
| `fonts` | 5 | 291.2 KiB (298,200 B) | 290.6 KiB | 290.6 KiB |
| `html_manifest` | 3 | 7.5 KiB (7,722 B) | 3.3 KiB | 2.5 KiB |
| `js` | 25 | 378.2 KiB (387,275 B) | 113.9 KiB | 98.0 KiB |
| `media_apng` | 8 | 8220.5 KiB (8,417,792 B) | 8035.2 KiB | 7017.0 KiB |
| `media_png_icons` | 20 | 476.0 KiB (487,430 B) | 472.8 KiB | 472.3 KiB |
| `media_png_static` | 12 | 6548.1 KiB (6,705,276 B) | 6550.0 KiB | 6548.2 KiB |
| `media_svg` | 34 | 640.4 KiB (655,736 B) | 68.8 KiB | 56.3 KiB |
| `media_webp` | 2 | 48.3 KiB (49,428 B) | 48.1 KiB | 48.0 KiB |
| **Total (`assets/web/`)** | **127** | **17182.7 KiB (17,595,109 B)** | **15730.0 KiB** | **14654.6 KiB** |

### Browser-Measured Cold-Load Page Bundles (Synthetic `readme_demo` Saved Briefing)

| Page | HTML (Brotli-11) | Core JS+CSS+JSON Files | Core Raw | Core Gzip-9 | Core Brotli-11 | All Static Assets (Brotli-11) |
|---|---:|---:|---:|---:|---:|---:|
| `/gm` | 9.0 KiB | 23 | 461.0 KiB | 120.5 KiB | 102.8 KiB | 1705.6 KiB (30 files) |
| `/schedule` | 6.2 KiB | 23 | 428.0 KiB | 110.4 KiB | 93.9 KiB | 858.5 KiB (28 files) |
| `/chat` | 5.7 KiB | 20 | 423.3 KiB | 107.3 KiB | 91.1 KiB | 1605.3 KiB (26 files) |

### Key Media Highlights (APNG Desk Scenes, WebP, Scene SVGs)

| Asset | Category | Raw | Gzip-9 | Brotli-11 | Notes |
|---|---|---:|---:|---:|---|
| `city-lights.svg` | `media_svg` | 14.2 KiB | 4.6 KiB | 3.8 KiB |  |
| `desk-secretary-animated.png` | `media_apng` | 1111.8 KiB | 1062.8 KiB | 975.0 KiB | 1024×1024, 54 frames @ 200.0 ms |
| `desk-secretary-day-animated.png` | `media_apng` | 914.3 KiB | 859.2 KiB | 749.5 KiB | 1024×1024, 54 frames @ 200.0 ms |
| `desk-secretary-f2-animated.png` | `media_apng` | 1143.4 KiB | 1142.5 KiB | 1001.4 KiB | 1024×1024, 46 frames @ 200.0 ms |
| `desk-secretary-f2-day-animated.png` | `media_apng` | 729.5 KiB | 729.8 KiB | 729.5 KiB | 1024×1024, 3 frames @ 1600.0 ms |
| `desk-secretary-m1-animated.png` | `media_apng` | 1250.0 KiB | 1246.4 KiB | 960.7 KiB | 1024×1024, 54 frames @ 200.0 ms |
| `desk-secretary-m1-day-animated.png` | `media_apng` | 1000.7 KiB | 998.8 KiB | 790.8 KiB | 1024×1024, 46 frames @ 200.0 ms |
| `desk-secretary-m2-animated.png` | `media_apng` | 1104.3 KiB | 1067.7 KiB | 974.1 KiB | 1024×1024, 54 frames @ 200.0 ms |
| `desk-secretary-m2-day-animated.png` | `media_apng` | 966.6 KiB | 928.0 KiB | 835.9 KiB | 1024×1024, 54 frames @ 200.0 ms |
| `first-light.svg` | `media_svg` | 4.0 KiB | 1.5 KiB | 1.3 KiB |  |
| `grass-block-day.svg` | `media_svg` | 270.8 KiB | 23.3 KiB | 18.8 KiB |  |
| `grass-block-night.svg` | `media_svg` | 274.4 KiB | 23.7 KiB | 19.0 KiB |  |
| `grass-block-stone-day.svg` | `media_svg` | 26.3 KiB | 2.4 KiB | 2.0 KiB |  |
| `grass-block-stone-night.svg` | `media_svg` | 26.3 KiB | 2.4 KiB | 2.0 KiB |  |
| `morning-clouds-continuation.webp` | `media_webp` | 34.4 KiB | 34.2 KiB | 34.2 KiB |  |
| `morning-clouds.webp` | `media_webp` | 13.9 KiB | 13.9 KiB | 13.9 KiB |  |
| `starry-sky.svg` | `media_svg` | 11.4 KiB | 4.1 KiB | 3.4 KiB |  |

### Font Payload & WOFF2 → TTF/OTF Evaluation (for Rune Bundling)

| Font (`assets/web/fonts/`) | Family | Glyphs | CJK (U+4E00–9FFF) | WOFF2 Raw | Decoded SFNT Raw | Decoded Gzip-9 | Decoded Brotli-11 | Expansion |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| `fusion-pixel-zh.woff2` | Fusion Pixel 12px Prop zh-Hans | 6,663 | 6,635 | 169.0 KiB | 921.8 KiB (otf) | 239.6 KiB | 169.2 KiB | 5.45× |
| `jersey-10.woff2` | Jersey 10 | 228 | 0 | 13.0 KiB | 44.1 KiB (ttf) | 16.8 KiB | 14.7 KiB | 3.4× |
| `lora-italic.woff2` | Lora | 889 | 0 | 89.3 KiB | 216.0 KiB (ttf) | 112.3 KiB | 95.0 KiB | 2.42× |
| `pixelify-sans.woff2` | Pixelify Sans | 239 | 0 | 11.7 KiB | 36.3 KiB (ttf) | 15.0 KiB | 13.1 KiB | 3.09× |
| `silkscreen.woff2` | Silkscreen | 218 | 0 | 8.2 KiB | 28.6 KiB (ttf) | 10.4 KiB | 9.2 KiB | 3.48× |

## 2. Backend HTML Fragment Rendering Latency & CPU

Deterministic synthetic fixture: `tests/browser/readme_demo.py::fixture` (day `2026-10-13`, 5 sections, `3,019` B document JSON, 10 warmup + 100 measured iterations).

| Operation | Output Bytes | Mean Wall (ms) | p50 Wall (ms) | p95 Wall (ms) | p99 Wall (ms) | Mean CPU (ms) |
|---|---:|---:|---:|---:|---:|---:|
| `briefing_web_edition_html` | 18,068 | 0.936 | 0.936 | 0.946 | 0.952 | 0.934 |
| `briefing_web_preview_shell_html` | 5,268 | 0.025 | 0.024 | 0.026 | 0.030 | 0.024 |
| `briefing_document_render_blocks_html` | 17,598 | 0.417 | 0.417 | 0.429 | 0.434 | 0.416 |
| `schedule_snapshot_week_html` | 18,150 | 7.772 | 7.656 | 8.334 | 9.160 | 7.764 |
| `schedule_snapshot_day_html` | 9,875 | 4.889 | 4.879 | 4.968 | 5.018 | 4.886 |
| `schedule_page_week_html` | 38,513 | 18.125 | 17.870 | 19.237 | 20.172 | 18.118 |
| `schedule_compact_json` | 2,590 | 4.025 | 3.927 | 4.302 | 4.526 | 4.021 |

## 3. Playwright UI Test Suite Baseline (`tests/browser/`)

- **Full suite inventory:** 47 files, 21,335 lines (960.0 KiB).
- **Representative offline subset:** 4/4 passed, **130.76 s** total wall time, **222.99 MiB** max single-process RSS (`/usr/bin/time %M`, excluding aggregate Chromium multi-process memory).

| Suite | Status | Wall Time (s) | Max Single-Process RSS (MiB) |
|---|---|---:|---:|
| `tests/browser/letters.py` | PASS | 1.24 | 121.1 |
| `tests/browser/desk_icons.py` | PASS | 85.54 | 223.0 |
| `tests/browser/weather_chart.py` | PASS | 4.60 | 140.0 |
| `tests/browser/schedule.py` | PASS | 39.39 | 137.1 |

## 4. Android WebView APK Baseline (`android/`)

- **Gradle build time (`assembleDebug assembleRelease --no-daemon`):** 11.48 s

| Variant | APK Path | Size | DEX (compressed) | Resources (`res/` + `.arsc`) | Native Libs |
|---|---|---:|---:|---:|---:|
| Debug | `android/app/build/outputs/apk/debug/app-debug.apk` | **1448.8 KiB** (1,483,620 B) | 964.1 KiB | 441.9 KiB | 0.0 KiB |
| Release (R8 + shrink) | `android/app/build/outputs/apk/release/app-release.apk` | **530.7 KiB** (543,487 B) | 69.3 KiB | 426.1 KiB | 0.0 KiB |

## 5. Live Browser & Real Device Measurement Harnesses

Metrics that depend on a live GPU, browser compositor, or physical Android phone cannot be captured accurately in a headless container. Use these reproducible commands on a live machine/device before and after Phase 6:

### Browser (WebGPU vs. CPU Fallback, TTFP/TTI, Tab RAM, Frame Pacing)
```bash
# 1. Start local synthetic GoodMorning server with a real saved briefing (tests/browser/readme_demo.py):
uv run --no-project --with 'Pillow>=10,<13' --with 'cryptography>=44' python -c "
import sys, tempfile; from pathlib import Path; sys.path[:0] = ['src', 'tests', 'tests/browser']; from readme_demo import NOW, fixture; from support import MockChamber; from goodmorning.web.briefing_server import BrowserApp, serve_live; d = Path(tempfile.mkdtemp(prefix='gm-live-')); fixture(d); print('Serving saved briefing at http://127.0.0.1:18791/gm'); serve_live(BrowserApp(runtime=d, now=lambda: NOW, chamber=MockChamber(d)), 18791)
"

# 2. Measure cold/warm TTFP, TTI, JS heap, and 10s scroll/APNG frame pacing in Chromium:
#    Compare default (WebGPU) vs CPU fallback (window.RUNE_CPU_FIRST = 'only' for Rune WASM):
chromium --enable-precise-memory-info --js-flags='--expose-gc' http://127.0.0.1:18791/gm
#    In DevTools Console / Performance panel: record 10s idle + 10s continuous scroll;
#    read performance.getEntriesByType('paint'), performance.memory.usedJSHeapSize,
#    and Chrome Task Manager tab footprint + GPU process memory.
```

### Android Device (`WebActivity` WebView vs. Native Rune `RuneActivity`)
```bash
# 1. Cold start time to interactive frame (repeat 5x, take median TotalTime/WaitTime):
adb shell am force-stop me.love765.goodmorning
adb shell am start -W -n me.love765.goodmorning/.Launcher

# 2. Memory (Total PSS, Java Heap, Native Heap, Graphics/EGL, WebView Private Dirty):
adb shell dumpsys meminfo me.love765.goodmorning

# 3. Frame pacing & jank while scrolling Briefing + Schedule (p50/p90/p95/p99 frame time):
adb shell dumpsys gfxinfo me.love765.goodmorning reset
#    <scroll for 15s on device>
adb shell dumpsys gfxinfo me.love765.goodmorning framestats

# 4. Idle CPU & battery drain (10 min idle on Briefing/Chat with 54-frame APNG):
adb shell dumpsys batterystats --reset
#    <wait 10 min with screen on>
adb shell dumpsys batterystats me.love765.goodmorning | head -n 60
```
