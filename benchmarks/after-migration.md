# GoodMorning UI Migration — Final "After" Benchmark Report (Phases 5 & 6)

- **Issue:** #504 (Migrate UI to Rust + Rune everywhere appropriate)
- **Before baseline:** [`benchmarks/baseline-before.json`](baseline-before.json) (`26001e2`)
- **After measurement base:** `8f9aef2` + Phase 5 & 6 cutover, SW caching, spike removal & workspace hygiene
- **Measured at (UTC):** `2026-12-26T20:09:15Z`
- **Host:** `Linux-7.0.0-43-generic-x86_64-with-glibc2.43` (`Python 3.14.4`, `rustc 1.100.0`)
- **Machine-readable data:** [`benchmarks/after-migration.json`](after-migration.json)
- **Scope & environment notes:**
  - PC stays browser-only via `gm_web` (a native desktop app was intentionally skipped per product decision).
  - Live Chromium measurements ran headless on CPU/SwiftShader fallback (no hardware GPU on this server); hardware WebGPU performance and GPU-accelerated idle CPU remain unmeasured here.

## 1. Executive Before vs. After Summary

| Metric | Before (Legacy HTML/JS/CSS & WebView) | After (Rust + Rune Web WASM & Native Android) | Change / Trade-off Notes |
|---|---:|---:|---|
| **Web `/gm` cold transfer** | **1,714.5 KiB** (`1,755,696 B`, *calculated* brotli-11 across 30 files + HTML in `baseline-before.json`) | **5,615.4 KiB** (`5,750,153 B`, *measured live wire* across 38 reqs; `gm_web_bg.wasm.br` = `5.05 MiB`) | Cold wire grows ~3.3× due to the one-time `5.05 MiB` brotli-11 WASM engine download; `0` JSPI, `0` `wgsl-compiler`, `0` `rune-render-fx`, `0` `webp` |
| **Web `/gm` warm transfer (repeat visit)** | Full HTML + revalidated static assets | **18.2 KiB** (`18,657 B` *measured live wire* across 4 dynamic reqs; uncompressed shell HTML = `12.1 KiB`, JSON APIs = `6.1 KiB`) | **19/19** `/rune-app/<hash>/*` served cache-first from SW `rune-app-v1`; **15/15** `/assets/<sha256>/*` immutable HTTP disk cache |
| **Web `/gm` warm first frame / route ready** | Multi-page HTML reload | **274.9 ms** first frame / **300.6 ms** route data ready *(headless SwiftShader)* | Parallel `/api/ui/bootstrap` prefetch + SW cache-first WASM |
| **Web 8× Desk APNGs (total raw file size)** | **8,220.5 KiB** (`8,417,792 B`, 1024×1024) | **1,324.9 KiB** (`1,356,652 B`, 384×384 staged web copies) | **-83.9% file size** (`914.3 KiB -> 132.9 KiB` for default day APNG) |
| **Web idle CPU (5s, headless SwiftShader)** | Browser DOM + CSS animations | **0.8%** static (`prefers-reduced-motion: reduce`), `80.4%` animated 5 FPS APNG on SwiftShader CPU fallback (`12.42 MiB` JS heap) | Hardware WebGPU idle CPU unmeasured on headless server |
| **Server initial `/gm` p99** | **0.952 ms** (`briefing_web_edition_html`, full server-rendered HTML) | **0.167 ms** (`rune_shell_html`) + **0.777 ms** (`/api/ui/bootstrap`) + **1.405 ms** (`/api/edition`) = **2.35 ms** sum; cached `.wasm.br` = **0.159 ms** | Initial load splits into 3 small requests (bootstrap prefetched in parallel with WASM); in-app route switches skip shell render (`77.33 MiB` server RSS with in-memory `ByteCache`) |
| **Server Schedule Week p99** | **20.172 ms** (`schedule_page_week_html`) / **9.160 ms** (`snapshot_week_html`) | **2.745 ms** (`api_schedule_week` JSON) | **7.3× faster** than legacy full week page (**3.3× faster** than week snapshot) |
| **Server Schedule Day p99** | **5.018 ms** (`schedule_snapshot_day_html`) | **2.529 ms** (`api_schedule_day` JSON) | **2.0× faster** |
| **Android `arm64-v8a` native `.so`** | `0 B` (relied on system Chromium WebView); Phase 0 spike = `33.20 MiB` | **24.54 MiB** (`25,733,088 B`, 16 KiB `0x4000` aligned, `JNI_OnLoad`) | **-26.1%** vs Phase 0 spike (`panic="abort"`, `-C force-unwind-tables=no`, LTO fat) |
| **Android Release APK** | **530.7 KiB** (`543,487 B`, thin WebView shell) | **25.18 MiB** (`26,403,596 B`, `app-localRelease.apk`) | Self-contained native Rune engine (`.so` stored uncompressed for Android 15 16 KiB mmap) |
| **UI Test Suite Speed** | **130.76 s** (4 legacy Playwright browser suite files; `223.0 MiB` max single-process RSS) | **19.19 s** (120 Rust headless/core/view tests across 8 crates) | Different scopes/harnesses (headless Rust unit/view tests vs. full Chromium E2E suites) |

## 2. Web WASM Bundle & Build Guards (`gm_web`)

Built with:
```bash
uv run --no-project --with brotli --with 'Pillow>=10,<13' python rust/scripts/build_web_app.py
```

- **Bundle hash:** `a3954f3dce853933` (`44` build-time `.br` / `.gz` sidecars emitted)
- **`wasm-opt -O1` (`--duplicate-function-elimination --merge-similar-functions --strip-debug --strip-producers`):** `19,512,244 B -> 18,055,141 B` (**-7.5% raw**)
- **Compatibility guards:** `0` `jspi`, `0` `wgsl-compiler`, `0` `rune-render-fx`, `0` `webp`, `0` `WebAssembly.Suspending`

| Artifact | Raw | Gzip-9 | Brotli-11 |
|---|---:|---:|---:|
| `gm_web_bg.wasm` | 17.22 MiB (`18,055,141 B`) | 6.92 MiB (`7,257,904 B`) | **5.05 MiB (`5,299,630 B`)** |
| `gm_web.js` | 129.9 KiB (`133,021 B`) | 20.3 KiB (`20,794 B`) | **16.4 KiB (`16,754 B`)** |
| `gm_web_bridge.js` | 10.2 KiB (`10,422 B`) | 3.5 KiB (`3,619 B`) | **3.0 KiB (`3,093 B`)** |
| `gm_web_shell.css` | 1.0 KiB (`987 B`) | 0.5 KiB (`556 B`) | **0.4 KiB (`454 B`)** |
| 8× 384×384 desk APNGs | **1.29 MiB (`1,356,652 B`)** | — | **-83.9% file size** vs `8.03 MiB` (`8,417,792 B`) 1024×1024 originals |

## 3. Live Chromium Cutover, Timings & Service Worker Caching

Verified against deterministic `tests/browser/readme_demo.py::fixture` (`2026-10-13`) at `1280×820` in headless Chromium (CPU/SwiftShader fallback):

- **Default `/gm` route (without `?ui=rune`):** renders Rune WASM shell (`data-gm-rune-shell="1"`), **0** console errors, **0** page errors, **0** HTTP `>= 400` responses.
- **Escape hatches & offline invariants:** `/gm?ui=legacy` serves legacy HTML and sets the sticky `GoodMorningUI=legacy` cookie (`?ui=rune` clears it); `/offline/gm` serves self-contained offline HTML by default.
- **Service Worker (`assets/web/sw.js` `rune-app-v1`):**
  - Caches all **19/19** `/rune-app/<16-hex-hash>/*` assets cache-first (`.wasm`, `.js`, `.css`, `snippets/*.js`, and staged 384×384 desk APNG), with `try`/`catch` fallback to live `fetch` on any Cache Storage failure.
  - Serializes pruning and retains up to the 2 most recently observed bundle hashes so late fetches from an older open tab never evict a newer active bundle, while superseded older hashes are pruned cleanly (verified both live in Chromium and in a Node Service Worker sandbox test).

| Load Phase (`/gm`, live wire) | `import_done` | `wasm_initialized` | `bootstrap_ready` | `first_frame` | `route_data_ready` | Measured Live Wire Bytes |
|---|---:|---:|---:|---:|---:|---:|
| **Cold load** | 37.6 ms | 684.7 ms | 718.6 ms | 1,918.0 ms | 1,925.4 ms | 5,615.4 KiB (`5,750,153 B`, 38 reqs) |
| **Warm reload (SW + HTTP cache)** | 106.1 ms | **169.0 ms** | **180.8 ms** | **274.9 ms** | **300.6 ms** | **18.2 KiB** (`18,657 B`, 4 dynamic reqs: `/gm` `12.1 KiB` uncompressed + `/api/*` `6.1 KiB` gzip; 19 SW hits + 15 immutable HTTP cache hits) |

- **Memory & Idle CPU (headless Chromium, SwiftShader CPU fallback):**
  - JS Heap (`performance.memory.usedJSHeapSize`): **12.42 MiB** (total multi-process Chromium tree RSS under software rendering: `1,454.76 MiB`).
  - Idle CPU over 5 s (`prefers-reduced-motion: reduce`, static idle): **0.8%** across the entire Chromium process tree.
  - Idle CPU over 5 s (animated 54-frame desk APNG under SwiftShader CPU fallback, no hardware GPU): `80.37%` (software pixel upload at 5 FPS; hardware WebGPU unmeasured on this headless server).

## 4. Server Latency & Memory (Deterministic `readme_demo` Fixture)

10 warmup + 100 measured iterations (`server_rss_mib = 77.33 MiB`, including in-memory `ByteCache` holding the `5.05 MiB` `.wasm.br` sidecar):

| Operation | Output Bytes | Mean (ms) | p50 (ms) | p95 (ms) | p99 (ms) | Before Comparison (p99 ms) |
|---|---:|---:|---:|---:|---:|---|
| `rune_shell_html` | 12,363 | 0.125 | 0.124 | 0.132 | **0.167** | Empty shell only; full initial `/gm` load = shell (`0.167`) + bootstrap (`0.777`) + edition (`1.405`) = **2.35 ms** sum vs `0.952 ms` legacy full HTML |
| `rune_wasm_br_cached` | 5,299,630 | 0.124 | 0.123 | 0.129 | **0.159** | Zero-copy `ByteCache` hit |
| `api_ui_bootstrap_gm` | 8,024 | 0.633 | 0.630 | 0.657 | **0.777** | Prefetched in parallel with WASM download |
| `api_edition_gm` | 23,268 | 1.241 | 1.239 | 1.260 | **1.405** | JSON payload for client-side Rune layout |
| `api_schedule_week` | 9,718 | 2.503 | 2.490 | 2.566 | **2.745** | `20.172 ms` (`schedule_page_week_html`, **7.3× faster**) / `9.160 ms` (`snapshot_week_html`, **3.3× faster**) |
| `api_schedule_day` | 4,451 | 2.308 | 2.304 | 2.337 | **2.529** | `5.018 ms` (`schedule_snapshot_day_html`, **2.0× faster**) |

## 5. Android Native Rune Release Build (`gm_android`)

Built with:
```bash
python3 rust/scripts/build_android_lib.py --abi arm64-v8a
(cd android && ./gradlew testDebugUnitTest assembleLocalRelease --no-daemon)
```

| Artifact | Size | Notes |
|---|---:|---|
| Before WebView `app-release.apk` | `530.7 KiB` (`543,487 B`) | Relied on system Chromium WebView (`0 B` native libs) |
| Phase 0 spike `libgm_spike.so` | `33.20 MiB` (`34,807,504 B`) | Unoptimized spike (`panic="unwind"`, `.eh_frame` included) |
| **Final `arm64-v8a/libgoodmorning_android.so`** | **24.54 MiB** (`25,733,088 B`) | `android-release` (`opt-level="z"`, `lto="fat"`, `panic="abort"`, `-C force-unwind-tables=no`, 16 KiB `0x4000` `PT_LOAD`, `JNI_OnLoad` verified) |
| **Final `app-localRelease.apk`** | **25.18 MiB** (`26,403,596 B`) | `native_libs`: `24.54 MiB` (stored uncompressed for 16 KiB mmap); `dex`: `195.9 KiB`; `res/`: `353.0 KiB`; `resources.arsc`: `58.7 KiB`; `testDebugUnitTest` + `assembleLocalRelease` passed in `46.0 s` |

## 6. Rust Workspace Hygiene & UI Test Speed

- Removed Phase 0 spike crate (`rust/crates/gm_spike/`) and `rust/scripts/stage_web_spike.py`.
- Audited all 8 remaining crates (`gm_core`, `gm_ui`, `gm_briefing`, `gm_schedule`, `gm_chat`, `gm_app`, `gm_web`, `gm_android`): removed transitional `SvgIcon` / `svg_icon` shim and unused `LettersListResponse` / `LetterResponse` aliases, trimmed unused dependencies (`gm_schedule` in `gm_web`/`gm_android`, unused `web-sys` features, redundant `gm_briefing` Rune feature list), scoped `gm_web`'s UI/WASM deps under `target_arch = "wasm32"` to eliminate host manifest warnings, and unified `gm_web` asset-URL validation on `gm_ui::assets::is_safe_same_origin_asset_url`.
- **Test suite execution time:** `120` Rust headless/core/view tests across 8 crates ran in **19.19 s** (warm), compared with **130.76 s** for the `4` representative legacy Playwright browser suite files (`baseline-before.json`). These cover different test harnesses and scopes (in-process Rust unit/headless view/AccessKit tests vs. full end-to-end Chromium browser flows).
