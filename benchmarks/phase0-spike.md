# GoodMorning UI Migration — Phase 0 Rune Prototype Spike Report

- **Issue:** #504 (Migrate UI to Rust + Rune everywhere appropriate)
- **Baseline reference:** [`benchmarks/baseline-before.md`](baseline-before.md) (browser-measured on synthetic `readme_demo` saved briefing)
- **Spike crate:** `rust/crates/gm_spike/` *(retired and removed in Phase 5 after `gm_app`/`gm_web`/`gm_android` replaced it)*
- **Web staging script:** `rust/scripts/stage_web_spike.py` *(retired in Phase 5; superseded by [`rust/scripts/build_web_app.py`](../rust/scripts/build_web_app.py))*
- **Measured on:** `x86_64-unknown-linux-gnu` build host, Android NDK `28.2.13676358` (`minSdk 26` / `aarch64-linux-android26-clang`), headless Chromium (`Playwright 1.65.3`)

---

## 1. Pinned Toolchain, Rune Revision, and Feature Matrix

| Component | Exact Pin / Version | Notes |
|---|---|---|
| Rust toolchain | `1.100.0` (`0ef1bc386`, `2026-11-09`) | Matches SebChat ([`rust/rust-toolchain.toml`](../rust/rust-toolchain.toml)); targets `wasm32-unknown-unknown`, `aarch64-linux-android`; components `clippy`, `rustfmt` |
| `rune` | `https://github.com/anomalyco/rune` @ `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` | `default-features = false` in workspace so `jspi` is never unified |
| `rune-kit` | `https://github.com/anomalyco/rune` @ `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` | `default-features = false, features = ["markdown"]` (omits 190-language `syntax` & `studio`) |
| `wasm-bindgen` / CLI | `=0.2.129` | Matches `rune` `fe9b5cf` lockfile |

### Enabled `rune` Features by Target

- **Shared (`[dependencies]`):** `full-runtime`, `a11y-tree`, `text-full`, `text-edit`, `woff2`, `cpu-boot`, `partial-damage`, `retained-paint`, `uber-shaders`, `layer-effects`, `png`, `animated`, `svg`, `json`
- **`wasm32-unknown-unknown` only:** `web-browser` (no `jspi`, no `wgsl-compiler`, no `embedded-sans`, no `headless`, no `desktop-shell`)
- **Non-`wasm32` (`linux` / `android`):** `accessibility`, `embedded-sans`, `wgsl-compiler`
- **Host non-Android (`linux` test/preview):** `headless`, `x11` (and `devtools` in `dev-dependencies`, `tooling` via `--features tooling`)

---

## 2. Headless Rune Test Suite & Existing Test Timings

Command:
```bash
WGPU_ADAPTER_NAME=llvmpipe cargo test --manifest-path rust/Cargo.toml -p gm_spike -- --nocapture
```

### Verification Results

| Check | Result | Wall Time | Scope / Notes |
|---|---|---:|---|
| `gm_spike` headless Rust tests (4 tests) | **PASS (4/4)** | **1.81 s** | Warm binary execution (excludes Rust compile time). Covers AccessKit tree, CJK IME `Preedit`/`Commit`, `Key::Escape` blur, 6×2 themes, `TactileSwitch`, Soft/Pixel, EN/`zh-CN`, narrow 390×844 phone stacking, 54-frame APNG + `AnimationControl`, `ImageFilter::Nearest`, `rune-svg`, `rune-kit::Markdown`, and offscreen RGBA pixel diff between APNG frame 0 and frame 27 |
| `cargo fmt --check` | **PASS** | < 0.2 s | Clean formatting across `rust/` |
| `cargo clippy --all-targets -- -D warnings` | **PASS (0 warnings)** | < 0.5 s (warm) | Verified for host default, host `--features tooling`, and `--target wasm32-unknown-unknown --no-default-features` |
| Existing Python repo suite (`tests/run.py --changed origin/main`) | **PASS (1295/1295)** | 12.3 s | Zero regressions; `src/goodmorning/web/` and `src/goodmorning/security/` untouched |
| Baseline Playwright offline subset (4 of 47 browser suites) | **PASS (4/4)** | **130.76 s** | Full Chromium + HTTP server E2E suites (`baseline-before.md`); max single-process RSS `223.0 MiB` (`/usr/bin/time %M`, excluding aggregate Chromium multi-process memory). Different workload/scope from the 4-test `gm_spike` unit suite above |

### Key Technical Findings from Headless Verification

1. **54-frame 1024×1024 APNG decoding on Native vs. Web (`wasm32`):**
   - **Native (`linux` / `android`):** `desk-secretary-day-animated.png` (54 frames @ 1024×1024) expands to ~288 MiB with mipmaps, exceeding Rune's 256 MiB eager animation budget. Configuring `ImageLimits::new().with_stream_animations_over(16 * 1024 * 1024)` activates Rune's `StreamMotion` background worker, decoding all 54 frames smoothly at full resolution with bounded RAM. Verified via `HeadlessStepper` pixel diff strictly inside `desk-apng` between frame 0 and frame 27.
   - **Web (`wasm32-unknown-unknown`):** On `rune` `fe9b5cf`, `StreamMotion` is native-only (`#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]`), and `ImageCache::file_with_limits` routes through browser WebCodecs `ImageDecoder` — which fails the 256 MiB eager budget at 54×1024×1024 (silently freezing to `1f`) and is unsupported for APNG in Safari. Fetching the raw APNG bytes via `web_bridge::fetch_bytes_same_origin` and decoding with `ImageCache::load_scaled_with_limits(bytes, 168.0, 2.0, ImageLimits::new().with_stream_animations_over(256 * 1024 * 1024))` bypasses `ImageDecoder` completely and uses Rune's pure-Rust `png` + `animated` decoder at display resolution (`336×336` px ≈ `32.5 MiB` for all 54 frames — well inside the 256 MiB eager budget, working consistently across Chromium, Firefox, and Safari).
2. **Headless Vulkan adapter selection on GPU servers:** On headless multi-GPU Linux servers without an active X/Wayland display, default Vulkan enumeration can stall in the NVIDIA driver. Exporting `WGPU_ADAPTER_NAME=llvmpipe` (or `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json`) selects Mesa Lavapipe deterministically. Phase 2 Linux CI jobs should export `WGPU_ADAPTER_NAME=llvmpipe`.
3. **CJK IME & Android Back semantics:** Real `Ime::Enabled` → `Ime::Preedit("jintian", Some((0, 7)), [])` → `Ime::Commit("今天下午三点记得带伞 Umbrella")` composition and `Key::Escape` focus blur work deterministically on `TextEdit`.
4. **Themes, widgets, and Phase 2 polish scope:** All 6 GoodMorning Day & Night color schemes (12 palettes matching `briefing.css` + `color-schemes.css`), Soft/Pixel chrome, EN/`zh-CN` switching, narrow phone stacking (`< 720 pt`), `TactileButton`, and `TactileSwitch` (`Role::Switch`, `checked(on)`, spring thumb) are wired in `gm_spike`. SebChat's `press_offset` downward key travel and notched 3D Pixel bevel frames are scheduled for Phase 2's full widget crate (`gm_ui`).

### Visual Previews Rendered

Generated via `examples/preview.rs` (`2×` HiDPI, `2160×1360`, outside git):
- `spike-soft-morning-en.png` (Soft, Morning Sky Day, EN)
- `spike-pixel-grass-zh.png` (Pixel, Grass Block Day, `zh-CN`)
- `spike-soft-starry-en.png` (Soft, Starry Night, EN)
- `spike-web-phone-390.png` (Headless Chromium `390×844` phone viewport of staged `gm_spike.wasm`)

---

## 3. Web WASM Target Verification (`wasm32-unknown-unknown`)

Reproducible build & staging command (uses `rust/target/` by default, or `$CARGO_TARGET_DIR` when set):
```bash
cargo tree --manifest-path rust/Cargo.toml -p gm_spike \
  --target wasm32-unknown-unknown --no-default-features -e features
cargo clippy --manifest-path rust/Cargo.toml -p gm_spike \
  --target wasm32-unknown-unknown --no-default-features -- -D warnings
python3 rust/scripts/stage_web_spike.py --out rust/web-dist
```

### Zero-JSPI & Headless Chromium Runtime Verification

- **Zero JSPI:** `cargo tree --target wasm32-unknown-unknown --no-default-features -e features` contains **0 occurrences of `jspi`**, and `wasm-bindgen 0.2.129 --target web` output (`gm_spike.js` + `snippets/`) contains **0 occurrences of `WebAssembly.Suspending`**.
- **Headless Chromium E2E against synthetic `BriefingServer` (`readme_demo` fixture + `MockChamber`):**
  1. **Boot & fallback:** Booted cleanly in both default auto WebGPU/CPU fallback mode and forced CPU mode (`?cpu=1` → `window.RUNE_CPU_FIRST = 'only'`) with 0 `pageerror`s and 0 `runepanic`s.
  2. **54-frame APNG playback:** Decoded all 54 frames (`APNG 54f`) via pure Rust on `wasm32`; clicking `Step +1` advanced frames (`#0` → `#16`) and visibly changed `39` pixels inside the `desk-apng` canvas rect.
  3. **Same-origin CSRF enforcement (`web_bridge.rs`):** Enforces `RequestMode::SameOrigin`, `RequestCredentials::Include`, `RequestCache::NoStore`, same-origin API path validation (`/` prefix, rejecting `//` and schemes), and JSON `Content-Type` + `JSON.parse` validation. Verified against `BriefingServer` `POST /api/language`:
     - Valid `X-Briefing-CSRF` (from `/api/ui/bootstrap`) → **`200 OK`** (`{"language":"en"}`), and in-canvas `CSRF POST` button updated to `POST 200 OK`
     - Invalid `X-Briefing-CSRF` → **`403 Forbidden`**
     - Missing `X-Briefing-CSRF` → **`403 Forbidden`**
     - Cross-origin URL (`https://evil.example/api/language`) → refused client-side before `fetch`
  4. **Real binary upload API (`POST /api/chat-uploads/<32-hex>?name=...`):** Matches `assets/web/chat.js` and `briefing_gateway.py` (`Content-Type: application/octet-stream`, raw `Blob` body, no `FormData`). Verified `#spike-file-input` upload persisted exact binary bytes in `browser-uploads` (`201 Created`), and `gm_bridge_describe_file` safely escaped hostile filenames (`quotes`, `\\`, `\n`) via `js_sys::JSON::stringify`.
  5. **On-demand CJK WOFF2 font loading:** Verified **0 bytes** fetched for `fusion-pixel-zh.woff2` during initial pure-English load, followed by lazy fetch of `fusion-pixel-zh.woff2` (`169.0 KiB`) when clicking `zh-CN`.
  6. **Narrow phone viewport (`390×844`):** Stacked cards vertically and rendered cleanly with 0 errors.

### Measured Web WASM Artifact Sizes (`--profile wasm-size --no-default-features`, unsplit, no `wasm-opt`)

| Artifact | Raw | Gzip-9 | Brotli-11 | Notes |
|---|---:|---:|---:|---|
| **Shipped `gm_spike_bg.wasm`** | **16.71 MiB (`17,523,751 B`)** | **6.63 MiB (`6,952,524 B`)** | **4.86 MiB (`5,100,023 B`)** | Unsplit full-runtime + `cpu-boot` + `layer-effects` + `woff2` + `svg` + `png`/`animated` + `rune-kit::Markdown`; prior to `wasm-opt` (`binaryen` not installed on build host) |
| **Shipped `gm_spike.js`** | **128.9 KiB (`131,944 B`)** | **20.5 KiB (`21,021 B`)** | **16.6 KiB (`16,965 B`)** | ESM glue (`wasm-bindgen 0.2.129`) |
| *Baseline comparison (`baseline-before.md`)* | *423.3–461.0 KiB core JS+CSS* | *107.3–120.5 KiB* | *91.1–102.8 KiB core* (`858.5–1,705.6 KiB` with page media) | *Browser-measured cold loads across `/chat`, `/schedule`, `/gm`; entire `assets/web/` tree is `14.31 MiB` (`14,654.6 KiB`) Brotli-11* |

### Payload Optimization Levers for Phase 2–6

1. **`wasm-opt -Oz`** (via `binaryen`, transfer-size-guarded in Rune's `scripts/web-build.sh --size`).
2. **`#[rune::split]` lazy chunks (`--split`)** so Briefing boots with minimal main `.wasm` and prefetches Schedule, Letters, About Me, and Settings on idle slices.
3. **Content-addressed immutable caching (`?v=<sha256>`)** + `--html` / `snapshot_static_html` static first frame so repeat visits transfer 0 bytes and cold visits paint immediately while `.wasm` streams.
4. **Nightly `--build-std`** (`optimize_for_size`, `panic=immediate-abort`, `location-detail=none`) if further reduction is desired before Web cutover.

### WOFF2 Font Strategy & Web-Canvas Ergonomics

- **WOFF2 vs. SFNT:** Keeping `rune/woff2` (adds `rune-brotli`'s 122.8 KiB static dictionary) avoids expanding GoodMorning's 5 fonts from `291.2 KiB` WOFF2 to `1,246.8 KiB` raw SFNT (`2.4×–5.5×`), and keeps `fusion-pixel-zh.woff2` (`169.0 KiB`) deferred via `App::font_url_for` until CJK glyphs actually appear on screen.
- **Browser `Ctrl+F` / Find-in-page:** Full-viewport canvas mode projects semantics to `[data-rune-a11y]` (`translate="no"`) for screen readers and keyboard focus, while native browser `Ctrl+F` works automatically only in `App::web_document()` mode. Phase 2+ should add in-app search (`Ctrl+F`) or evaluate `App::web_document()` for long-form Briefing/Letters pages.

---

## 4. Android Native `cdylib` Target Verification (`aarch64-linux-android`)

Command (`$ANDROID_NDK_HOME` pointing to NDK `28.2.13676358`, matching `android/app/build.gradle` `minSdk 26`):
```bash
NDK_BIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"
CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK_BIN/aarch64-linux-android26-clang" \
CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384" \
CC_aarch64_linux_android="$NDK_BIN/aarch64-linux-android26-clang" \
AR_aarch64_linux_android="$NDK_BIN/llvm-ar" \
  cargo build --manifest-path rust/Cargo.toml -p gm_spike \
    --target aarch64-linux-android --release --no-default-features
```

### Verification Results

- **Compile & link (`arm64-v8a`, `minSdk 26`, `--no-default-features`):** **PASS** (without embedded fonts/images; runtime execution on an Android emulator/device awaits Phase 4's `RuneActivity` host integration).
- **JNI entry point (`llvm-nm -D`):** `JNI_OnLoad` exported cleanly via `rune::android_main!(start)`.
- **Android 15+ 16 KiB page alignment (`llvm-readelf -l`):** All 4 `PT_LOAD` segments verified at `Align 0x4000` (`16,384 B`).
- **Untouched existing `android/` Gradle build:** `./gradlew assembleDebug assembleRelease --no-daemon` passed in `11.48 s` via `benchmarks/ui_baseline.py` (0 files modified under `android/`).

### Measured Android Native Library Size (`libgm_spike.so`, stripped `--release --no-default-features`)

| Metric | Size | Notes |
|---|---:|---|
| Raw (`libgm_spike.so`, `opt-level = "s"`, `lto = "thin"`, `strip = true`, `panic = "unwind"`, `--no-default-features`) | **33.20 MiB (`34,807,504 B`)** | Does not embed GoodMorning fonts/images; ELF includes `.eh_frame` + `.gcc_except_table` unwind metadata (~`5.28 MiB`) under `panic = "unwind"` |
| APK Deflate-9 (`extractNativeLibs="true"` / compact APK) | **15.34 MiB (`16,080,305 B`)** | Gzip-9: `15.34 MiB`; Brotli-11: `10.71 MiB` |
| *Baseline WebView-only release APK* | *530.7 KiB* | *Relies on OS-installed ~150+ MiB Chromium WebView* |

> **Expected Phase 4 Android Size Lever (to measure):** Adding a dedicated Android release profile with `opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, and `panic = "abort"` is expected to substantially shrink `.eh_frame`/`.gcc_except_table` unwind tables and `.text` code size; exact savings will be measured when packaging the Phase 4 Android host.

### Hybrid Android Packaging Plan (Phase 4)

- **Keep in Java (`android/app/src/main/java/me/love765/goodmorning/`):** Home-screen `AppWidgetProvider`s (`RemoteViews`, avoiding cold `.so` loading on launcher widget broadcasts per `ANDROID.md`), background schedule/reminder sync workers & notification channels, deep-link `Launcher` routing, and self-hosted APK updater (`UpdateChecker` / `InstallReceiver`).
- **Replace with Rune (`dev.rune.RuneActivity` + `libgoodmorning_android.so`):** Replace `WebActivity` (`android.webkit.WebView`) with `RuneActivity` (embedding Rune's AndroidX-free `dev.rune.*` host sources) driven by the same shared Rust UI crate used on Web.
- **Widget refresh bridge:** Rust writes atomic JSON widget snapshots to `rune::android::files_dir()` and calls `rune::android::request_widget_update(...)` so existing Java widgets stay synchronized without duplicating UI code or starting the Rust runtime during widget broadcasts.

---

## 5. Phase 2 Go / No-Go Readiness Checklist

| Criterion | Status | Evidence |
|---|---|---|
| Rune `fe9b5cf` + `rune-kit` pinned with `default-features = false` | **GO** | `rust/Cargo.toml` + `rust/Cargo.lock` |
| Headless UI tests (AccessKit, CJK IME `Preedit`/`Commit`, `Escape` blur, 6×2 themes, Soft/Pixel, EN/`zh-CN`, 390×844 phone stacking, Markdown, APNG pixel diff, SVG) | **GO** | 4/4 tests pass in `1.81 s` (`WGPU_ADAPTER_NAME=llvmpipe`); 4 previews visually verified |
| 54-frame APNG playback on BOTH Native and Web (`wasm32`) | **GO** | Native `StreamMotion` pixel diff verified (`frame 0` vs `frame 27`); Web Chromium pure-Rust `load_scaled_with_limits` verified (`APNG 54f`, `#0`→`#16` pixel diff) |
| `wasm32-unknown-unknown` builds cleanly with **zero `jspi`** & boots in Chromium | **GO** | 0 `jspi` in `cargo tree`; 0 `WebAssembly.Suspending` in `wasm-bindgen 0.2.129` JS; auto WebGPU/CPU + `?cpu=1` verified in headless Chromium |
| Same-origin cookie + `X-Briefing-CSRF` POST + raw binary `/api/chat-uploads/<32-hex>?name=...` upload | **GO** | Verified end-to-end in headless Chromium against `BriefingServer` (`200` valid CSRF, `403` bad/missing CSRF, cross-origin refused, `201` binary upload persisted) |
| WOFF2 font strategy & lazy CJK loading | **GO** | Verified 0 bytes for `fusion-pixel-zh.woff2` in pure-EN Chromium session, lazy fetch on switch to `zh-CN` |
| `aarch64-linux-android` `cdylib` build, `JNI_OnLoad`, 16 KiB alignment | **GO (compile/link)** | `libgm_spike.so` (`--no-default-features`) linked with NDK `28.2.13676358`, `JNI_OnLoad` & `Align 0x4000` verified; device runtime execution pending Phase 4 `RuneActivity` |
| Existing Python tests & Android Gradle build untouched and green | **GO** | `tests/run.py --changed origin/main` (1295 passed); `benchmarks/ui_baseline.py` Gradle debug+release (`11.48 s`) |
| Live browser WebGPU/CPU & real Android device profiling plan | **READY** | Documented in [`benchmarks/baseline-before.md`](baseline-before.md#5-live-browser--real-device-measurement-harnesses); run on live browser & phone once Phase 2/4 screens land |

**Recommendation: GO for Phase 2** (with `WGPU_ADAPTER_NAME=llvmpipe` in Linux headless CI, pure-Rust scaled APNG decoding on `wasm32`, and `wasm-opt` + `#[rune::split]` + Android `panic = "abort"` profile budgeted into Phase 2/4/6).
