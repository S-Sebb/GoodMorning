# GoodMorning UI Migration — Phase 0 Rune Prototype Spike Report

- **Issue:** #504 (Migrate UI to Rust + Rune everywhere appropriate)
- **Baseline reference:** [`benchmarks/baseline-before.md`](baseline-before.md) (measured on `db9b216`)
- **Spike crate:** [`rust/crates/gm_spike/`](../rust/crates/gm_spike/)
- **Measured on:** `yanglab16` (`x86_64-unknown-linux-gnu`), Android NDK `28.2.13676358` (`minSdk 26` / `aarch64-linux-android26-clang`)

---

## 1. Pinned Toolchain, Rune Revision, and Feature Matrix

| Component | Exact Pin / Version | Notes |
|---|---|---|
| Rust toolchain | `1.100.0` (`0ef1bc386`, `2026-11-09`) | Matches SebChat (`rust/rust-toolchain.toml`); targets `wasm32-unknown-unknown`, `aarch64-linux-android`; components `clippy`, `rustfmt` |
| `rune` | `https://github.com/anomalyco/rune` @ `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` | `default-features = false` in workspace so `jspi` is never unified |
| `rune-kit` | `https://github.com/anomalyco/rune` @ `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` | `default-features = false, features = ["markdown"]` (omits 190-language `syntax` & `studio`) |
| `wasm-bindgen` / CLI | `=0.2.129` | Matches `rune` `fe9b5cf` lockfile |

### Enabled `rune` Features by Target

- **Shared (`[dependencies]`):** `full-runtime`, `a11y-tree`, `text-full`, `text-edit`, `woff2`, `cpu-boot`, `partial-damage`, `retained-paint`, `uber-shaders`, `layer-effects`, `png`, `animated`, `svg`, `json`
- **`wasm32-unknown-unknown` only:** `web-browser` (no `jspi`, no `wgsl-compiler`, no `embedded-sans`, no `headless`, no `desktop-shell`)
- **Non-`wasm32` (`linux` / `android`):** `accessibility`, `embedded-sans`, `wgsl-compiler`
- **Host non-Android (`linux` test/preview):** `headless`, `x11` (and `devtools` in `dev-dependencies`, `tooling` via `--features tooling`)

---

## 2. Headless Rune Test Suite & Runtime Comparison

Command:
```bash
WGPU_ADAPTER_NAME=llvmpipe cargo test --manifest-path rust/Cargo.toml -p gm_spike -- --nocapture
```

### Results

| Check | Result | Wall Time | Notes |
|---|---|---:|---|
| `gm_spike` headless tests (3 tests) | **PASS (3/3)** | **1.47 s** | Includes AccessKit tree, CJK IME `Preedit`/`Commit`, `Escape` blur, 6×2 themes, `TactileSwitch`, Soft/Pixel, EN/`zh-CN`, 54-frame APNG + `AnimationControl`, `ImageFilter::Nearest`, `rune-svg`, `rune-kit::Markdown`, and offscreen RGBA→PNG capture |
| `cargo fmt --check` | **PASS** | < 0.2 s | Clean formatting across `rust/` |
| `cargo clippy --all-targets -- -D warnings` | **PASS (0 warnings)** | 0.26 s (warm) | Verified for default host, `--features tooling`, and `--target wasm32-unknown-unknown --no-default-features` |
| Existing Python repo suite (`tests/run.py --changed origin/main`) | **PASS (1288/1288)** | 12.2 s | Zero regressions; `src/goodmorning/web/` and `src/goodmorning/security/` untouched |
| Baseline Playwright offline subset (4 of 47 files) | PASS (4/4) | **163.52 s** | Peak RSS `217.85 MiB` (`baseline-before.md`) |

**Takeaway:** Running full semantic + pixel-output UI verification in headless Rune takes **1.47 s** — **~111× faster** than just the 4-file Playwright subset (`163.52 s`).

### Key Technical Findings from Headless Verification

1. **54-frame 1024×1024 APNG streaming budget (`ImageLimits`):** GoodMorning's `desk-secretary-day-animated.png` (54 frames @ 1024×1024) expands to ~288 MiB with mipmaps, which exceeds Rune's default 256 MiB eager frame budget and silently degrades to a static frame-0 image. Configuring `ImageLimits::new().with_stream_animations_over(16 * 1024 * 1024)` streams all 54 frames smoothly while keeping resident memory bounded and preserving deterministic `AnimationControl::seek_frame(...)`.
2. **Headless Vulkan adapter selection on GPU servers:** On `yanglab16` (multi-GPU Linux server without an active X/Wayland display), default Vulkan enumeration stalls inside NVIDIA's headless Vulkan driver. Setting `WGPU_ADAPTER_NAME=llvmpipe` (or `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json`) selects Mesa Lavapipe deterministically and completes all headless GPU tests + 2× HiDPI previews in ~1.5 s. Phase 2 CI workflows running on self-hosted `yanglab16` runners must export `WGPU_ADAPTER_NAME=llvmpipe`.
3. **CJK IME & Android Back semantics:** Real `Ime::Enabled` → `Ime::Preedit("jintian", Some((0, 7)), [])` → `Ime::Commit("今天下午三点记得带伞 Umbrella")` composition and `Key::Escape` focus blur work deterministically on `TextEdit` via `Runtime::ime` and `Runtime::key`.
4. **All 6 Day + 6 Night GoodMorning themes & Soft/Pixel chrome:** All 6 GoodMorning color scheme slots (Classic, Warm/Starry, Morning Sky/City Lights, First Light/Midnight Violet, Grass Block, Picnic) drive `TactileButton`, `TactileSwitch` (`Role::Switch`, `checked(on)`, spring thumb), cards, and `rune_kit::MarkdownStyle` cleanly across both Soft and Pixel styles and EN/`zh-CN` locales.

### Visual Previews Rendered (2× HiDPI, 2160×1360)

Generated via `examples/preview.rs` into local scratch (not committed to git):
- `spike-soft-morning-en.png` (Soft, Morning Sky Day, EN — `329.5 KiB`)
- `spike-pixel-grass-zh.png` (Pixel, Grass Block Day, `zh-CN` — `267.4 KiB`)
- `spike-soft-starry-en.png` (Soft, Starry Night, EN — `316.6 KiB`)

---

## 3. Web WASM Target Verification (`wasm32-unknown-unknown`)

Commands:
```bash
cargo tree --manifest-path rust/Cargo.toml -p gm_spike \
  --target wasm32-unknown-unknown --no-default-features -e features
cargo clippy --manifest-path rust/Cargo.toml -p gm_spike \
  --target wasm32-unknown-unknown --no-default-features -- -D warnings
cargo build --manifest-path rust/Cargo.toml -p gm_spike \
  --target wasm32-unknown-unknown --profile wasm-size --no-default-features
wasm-bindgen --target web --out-dir /tmp/web-dist \
  target/wasm32-unknown-unknown/wasm-size/gm_spike.wasm
```

### Zero-JSPI Verification

- `cargo tree --target wasm32-unknown-unknown --no-default-features -e features`: **0 occurrences of `jspi`**.
- Generated `wasm-bindgen` output (`gm_spike.js` + `snippets/`): **0 occurrences of `WebAssembly.Suspending`**.
- Same-origin auth/CSRF bridge (`rust/crates/gm_spike/src/web_bridge.rs`) uses `js_sys::futures::spawn_local` + `AppHandle::update_if`, `RequestCredentials::Include`, `X-Briefing-CSRF`, and `js_sys::futures::future_to_promise` for `FormData` multipart uploads (`gm_bridge_upload_file`) and file/clipboard metadata (`gm_bridge_describe_file`) without JSPI or `wasm-bindgen-futures`. This preserves full Safari, Firefox, and Chromium < 137 support.

### Measured Web WASM Artifact Sizes (`--profile wasm-size --no-default-features`, unsplit, no `wasm-opt`)

| Artifact | Raw | Gzip-9 | Brotli-11 | Notes |
|---|---:|---:|---:|---|
| Pre-bindgen `gm_spike.wasm` | 21.73 MiB (`22,785,267 B`) | 7.74 MiB (`8,111,876 B`) | 5.24 MiB (`5,491,246 B`) | Includes `3.74 MiB` `__wasm_bindgen_unstable` metadata stripped by `wasm-bindgen` |
| **Shipped `gm_spike_bg.wasm`** | **16.70 MiB (`17,512,406 B`)** | **6.63 MiB (`6,948,591 B`)** | **4.86 MiB (`5,097,617 B`)** | Unsplit full-runtime + `cpu-boot` + `layer-effects` + `woff2` + `svg` + `png`/`animated` + `rune-kit::Markdown` |
| **Shipped `gm_spike.js`** | **126.4 KiB (`129,466 B`)** | **20.1 KiB (`20,569 B`)** | **16.2 KiB (`16,612 B`)** | ESM glue (`wasm-bindgen 0.2.129`) |
| *Baseline comparison (`assets/web/`)* | *387.7–419.5 KiB core JS+CSS+JSON* | *106.4–112.8 KiB* | *90.1–95.5 KiB* | *Total `assets/web/` is `14.65 MiB` Brotli-11 (APNGs + scene PNGs)* |

### Payload Analysis & Phase 2/6 Optimization Levers

The unsplit Phase 0 spike ships at **4.86 MiB Brotli-11**, which is expected for an unoptimized, unsplit full-runtime WASM canvas app before `wasm-opt` and code splitting. Phase 2–6 can materially reduce cold-load transfer cost via Rune's built-in tooling (`WEB.md`):
1. **`wasm-opt -Oz`** (via `binaryen`, not installed on `yanglab16` during Phase 0) with transfer-size guard (`scripts/web-build.sh --size`).
2. **`#[rune::split]` lazy chunks (`--split`)** so Briefing boots with minimal main `.wasm` and defers Schedule, Letters, About Me, Settings, and secondary dialogs to idle-prefetched chunks.
3. **Immutable content-addressed caching (`?v=<sha256>`)** + `App::snapshot_static_html` / `--html` first-frame shell so repeat visits transfer 0 bytes and cold visits paint immediately while `.wasm` streams.
4. **Nightly `--build-std`** (`optimize_for_size`, `panic=immediate-abort`, `location-detail=none`) if further reduction is desired before Web cutover.

### WOFF2 Font Handling vs. SFNT Conversion

- Enabling Rune's `woff2` feature adds `rune-brotli` (122.8 KiB RFC 7932 static dictionary) to `.wasm`, but avoids converting GoodMorning's 5 WOFF2 fonts to raw SFNT (`291.2 KiB` WOFF2 vs. `1,246.8 KiB` raw SFNT — a **2.4×–5.5×** expansion; `fusion-pixel-zh.woff2` alone expands from `169.0 KiB` to `921.8 KiB`).
- On `wasm32`, `gm_spike` registers brand fonts via `App::font_url` / `App::font_url_later` and defers `fusion-pixel-zh.woff2` via `App::font_url_for("fonts/fusion-pixel-zh.woff2", &[0x3000..=0x303F, 0x4E00..=0x9FFF, 0xFF00..=0xFFEF])` so English sessions pay 0 bytes for CJK fonts while Chinese sessions fetch the 169 KiB WOFF2 on demand.
- **Decision:** Keep `woff2` enabled and serve existing `.woff2` files over HTTP rather than bundling raw SFNT into `.wasm`.

### Web-Canvas Ergonomics Notes

- **WebGPU + CPU fallback:** [`rust/crates/gm_spike/web/index.html`](../rust/crates/gm_spike/web/index.html) documents mounting with automatic WebGPU→CPU fallback (`CpuFirst::Auto`), forced CPU testing (`?cpu=1` → `window.RUNE_CPU_FIRST = 'only'`), `runegpufallback` / `runepanic` event handling, and `<link rel="preload" as="font" type="font/woff2">`.
- **Browser `Ctrl+F` / Find-in-page & Accessibility:** In full-viewport app mode, Rune mirrors semantics onto `[data-rune-a11y]` (`translate="no"`), which drives screen readers and keyboard focus, while native browser `Ctrl+F` works automatically only in `App::web_document()` mode. For interactive app views (Briefing, Chat, Schedule), Phase 2+ should either provide an in-app `Ctrl+F` search bar or evaluate `App::web_document()` for long-form Briefing/Letters pages.
- **IME mirror & clipboard/file upload:** Rune manages a hidden DOM IME proxy for CJK composition; file selection (`<input type="file">`) and clipboard image paste (`paste` event) bridge cleanly into Rust via `gm_bridge_describe_file` + `gm_bridge_upload_file` using `FormData` with `credentials: "include"` and `X-Briefing-CSRF`.

---

## 4. Android Native `cdylib` Target Verification (`aarch64-linux-android`)

Commands:
```bash
NDK_BIN=/home/tony/t3-apps/_shared/android-sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin
CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK_BIN/aarch64-linux-android26-clang" \
CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384" \
CC_aarch64_linux_android="$NDK_BIN/aarch64-linux-android26-clang" \
AR_aarch64_linux_android="$NDK_BIN/llvm-ar" \
  cargo build --manifest-path rust/Cargo.toml -p gm_spike \
    --target aarch64-linux-android --release --no-default-features
```

### Verification Results

- **Compile & link (`arm64-v8a`, `minSdk 26`):** **PASS** (both with and without `embedded-assets`).
- **JNI entry point (`llvm-nm -D`):** `0000000000a50244 T JNI_OnLoad` exported cleanly via `rune::android_main!(start)`.
- **Android 15+ 16 KiB page alignment (`llvm-readelf -l`):** Verified all 4 `PT_LOAD` segments have `Align 0x4000` (`16,384 B`).
- **Untouched existing `android/` Gradle build (`JAVA_HOME=/usr/lib/jvm/java-17-openjdk-amd64 ./gradlew assembleDebug --no-daemon`):** **PASS in 13 s** (0 files modified under `android/`).

### Measured Android Native Library Size (`libgm_spike.so`, stripped `--release --no-default-features`)

| Metric | Size | Notes |
|---|---:|---|
| Raw (`libgm_spike.so`, `opt-level = "s"`, `lto = "thin"`, `strip = true`, `panic = "unwind"`) | **33.19 MiB (`34,803,408 B`)** | ELF breakdown: `.text` `22.74 MiB`, `.rodata` `3.18 MiB`, `.eh_frame` + `.gcc_except_table` `5.28 MiB` |
| APK Deflate-9 (`extractNativeLibs="true"` / compact APK) | **15.33 MiB (`16,077,741 B`)** | Gzip-9: `15.33 MiB`; Brotli-11: `10.70 MiB` |
| *Baseline WebView-only release APK* | *530.7 KiB* | *Relies on OS-installed ~150+ MiB Chromium WebView* |

> **Android Size Lever for Phase 4:** Switching Android release builds to a dedicated profile with `opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, and `panic = "abort"` immediately eliminates the `5.28 MiB` of `.eh_frame` + `.gcc_except_table` unwind tables and trims `.text` further.

### Hybrid Android Packaging Plan (Phase 4)

GoodMorning's Android app owns OS-level background features that must stay in Java/Kotlin outside Rune's `SurfaceView` lifecycle:
- **Keep in Java (`android/app/src/main/java/me/love765/goodmorning/`):** Home-screen `AppWidgetProvider`s (`RemoteViews`, avoiding cold `.so` loading on launcher widget broadcasts per `ANDROID.md`), background schedule/reminder sync workers & notification channels, deep-link `Launcher` routing, and self-hosted APK updater (`UpdateChecker` / `InstallReceiver`).
- **Replace with Rune (`dev.rune.RuneActivity` + `libgoodmorning_android.so`):** Replace `WebActivity` (`android.webkit.WebView`) with `RuneActivity` (embedding Rune's AndroidX-free `dev.rune.*` Kotlin/Java host sources) driven by the same shared Rust UI crate used on Web.
- **Widget refresh bridge:** Rust writes atomic JSON widget snapshots to `rune::android::files_dir()` and calls `rune::android::request_widget_update(...)` so existing Java widgets stay live without duplicating UI code or starting the Rust runtime during widget broadcasts.

---

## 5. Phase 2 Go / No-Go Readiness Checklist

| Criterion | Status | Evidence |
|---|---|---|
| Rune `fe9b5cf` + `rune-kit` pinned with `default-features = false` | **GO** | `rust/Cargo.toml` + `rust/Cargo.lock` |
| Headless UI tests (AccessKit, CJK IME `Preedit`/`Commit`, `Escape` blur, 6×2 themes, Soft/Pixel, EN/`zh-CN`, Markdown, APNG, SVG, RGBA→PNG) | **GO** | 3/3 tests pass in `1.47 s` (`WGPU_ADAPTER_NAME=llvmpipe`); 3× 2160×1360 previews visually verified |
| 54-frame 1024×1024 APNG playback without falling back to frame 0 | **GO** | `ImageLimits::with_stream_animations_over(16 MiB)` decodes all 54 frames + deterministic `AnimationControl` seeking |
| `wasm32-unknown-unknown` builds cleanly with **zero `jspi`** | **GO** | 0 `jspi` in `cargo tree`; 0 `WebAssembly.Suspending` in `wasm-bindgen 0.2.129` JS output |
| Same-origin cookie + `X-Briefing-CSRF` + `FormData` upload bridge on `wasm32` | **GO** | `web_bridge.rs` passes `cargo clippy --target wasm32-unknown-unknown -- -D warnings` |
| WOFF2 font strategy decided (no SFNT bloat) | **GO** | `rune/woff2` + lazy `App::font_url_for` for `fusion-pixel-zh.woff2` (169 KiB vs. 922 KiB SFNT) |
| `aarch64-linux-android` `cdylib` links for `minSdk 26`, exports `JNI_OnLoad`, 16 KiB aligned | **GO** | `libgm_spike.so` built with NDK `28.2.13676358`, `JNI_OnLoad` & `Align 0x4000` verified |
| Existing Python tests & Android Gradle build untouched and green | **GO** | `tests/run.py --changed origin/main` (1288 passed); `android/gradlew assembleDebug` (13 s) |
| Live WebGPU vs. CPU fallback & real Android device profiling plan | **READY** | Documented in [`benchmarks/baseline-before.md`](baseline-before.md#5-live-browser--real-device-measurement-harnesses); execute on live browser & phone once Phase 2/4 screens land |

**Recommendation: GO for Phase 2** (with `WGPU_ADAPTER_NAME=llvmpipe` in Linux headless CI, `ImageLimits::with_stream_animations_over(16 MiB)` for desk APNGs, and `wasm-opt` + `#[rune::split]` + Android `panic = "abort"` profile budgeted into Phase 2/4/6).
