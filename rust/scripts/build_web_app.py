#!/usr/bin/env python3
"""Build and stage GoodMorning's live Web WASM app (`gm_web`) into a static folder.

Builds `gm_web` for `wasm32-unknown-unknown` (`--profile wasm-size --no-default-features`),
verifies ZERO `jspi` and ZERO `wgsl-compiler` in `cargo tree`, runs `wasm-bindgen --target web`,
enforces ZERO `WebAssembly.Suspending` in generated JS glue, stages the entire bundle under a
single content-hashed immutable directory `<out>/<bundle_hash>/` (so `gm_web_bg.wasm`,
`gm_web.js`, `gm_web_bridge.js`, `gm_web_shell.css`, AND `snippets/...` are all content-addressed),
emits build-time precompressed `.br` (brotli-11) and `.gz` (gzip-9) sidecars for zero-latency
serving in `briefing_server.py` and `briefing_gateway.py`, and prints exact raw / gzip-9 /
brotli-11 sizes.

Usage:
  python3 rust/scripts/build_web_app.py
  python3 rust/scripts/build_web_app.py --out rust/web-dist/app
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RUST_DIR = ROOT / "rust"
WEB_SRC_DIR = RUST_DIR / "crates" / "gm_web" / "web"

COMPRESSIBLE_SUFFIXES = {".wasm", ".js", ".css", ".woff2", ".ttf"}
STAGED_WEB_FONTS = ("ebgaramond-regular.woff2",)
RUNE_INTER_FONTS = ("Inter-Regular.ttf", "Inter-Medium.ttf", "Inter-SemiBold.ttf")
WEB_APNG_SIZE = (384, 384)
WASM_OPT_FEATURE_FLAGS = [
    "--enable-bulk-memory",
    "--enable-nontrapping-float-to-int",
    "--enable-sign-ext",
    "--enable-mutable-globals",
    "--enable-simd",
    "--enable-reference-types",
]
# LLVM `wasm-size` (`opt-level="z"`, `lto="fat"`) already shrinks individual functions heavily.
# Binaryen `-Oz` trims ~10.7% raw bytes via aggressive local/instruction reordering, but that
# raises bytecode entropy and inflates brotli-11 (+3.1%) and gzip-9 (+1.9%) wire transfers.
# `-O1` + duplicate/similar-function merging strictly shrinks raw (-7.4%), gzip-9 (-1.9%),
# and brotli-11 (-1.4%) together in ~4s. `--wasm-opt-level Oz` stays available if raw size
# alone is preferred over compressed transfer size.
WASM_OPT_PROFILES: dict[str, list[str]] = {
    "O1": [
        "-O1",
        "--duplicate-function-elimination",
        "--merge-similar-functions",
        "--strip-debug",
        "--strip-producers",
        *WASM_OPT_FEATURE_FLAGS,
    ],
    "Oz": [
        "-Oz",
        *WASM_OPT_FEATURE_FLAGS,
    ],
}


def find_wasm_opt() -> str | None:
    override = os.environ.get("WASM_OPT", "").strip()
    if override:
        resolved = shutil.which(override)
        if not resolved:
            raise FileNotFoundError(f"WASM_OPT executable not found: {override}")
        return resolved
    return shutil.which("wasm-opt")


def find_wasm_dis(wasm_opt_bin: str | None) -> str | None:
    if wasm_opt_bin:
        sibling = Path(wasm_opt_bin).resolve().with_name("wasm-dis")
        if sibling.is_file() and os.access(sibling, os.X_OK):
            return str(sibling)
    return shutil.which("wasm-dis")


def detect_wasm_simd128(wasm_file: Path, wasm_opt_bin: str | None) -> bool | None:
    """Inspects `wasm_file` for emitted WASM SIMD128 (`v128`) instructions.

    Uses Binaryen `wasm-dis` when available, falling back to `wasm-opt` feature validation
    without `--enable-simd`. Returns `None` only when neither Binaryen tool is installed.
    """
    wasm_dis_bin = find_wasm_dis(wasm_opt_bin)
    if wasm_dis_bin:
        proc = subprocess.run(
            [wasm_dis_bin, *WASM_OPT_FEATURE_FLAGS, str(wasm_file)],
            check=True,
            text=True,
            capture_output=True,
        )
        return any(
            token in proc.stdout
            for token in (
                "v128.",
                "i8x16.",
                "i16x8.",
                "i32x4.",
                "i64x2.",
                "f32x4.",
                "f64x2.",
            )
        )
    if wasm_opt_bin:
        no_simd_flags = [f for f in WASM_OPT_FEATURE_FLAGS if f != "--enable-simd"]
        probe_out = wasm_file.with_name(wasm_file.name + ".simd-probe")
        try:
            proc = subprocess.run(
                [
                    wasm_opt_bin,
                    "--validate",
                    *no_simd_flags,
                    str(wasm_file),
                    "-o",
                    str(probe_out),
                ],
                text=True,
                capture_output=True,
            )
            return (
                proc.returncode != 0 and "simd" in (proc.stderr + proc.stdout).lower()
            )
        finally:
            probe_out.unlink(missing_ok=True)
    return None


def optimize_wasm(
    wasm_file: Path, wasm_opt_bin: str, flags: list[str]
) -> tuple[int, int]:
    before_size = wasm_file.stat().st_size
    optimized = wasm_file.with_name(wasm_file.name + ".opt")
    try:
        run([wasm_opt_bin, *flags, str(wasm_file), "-o", str(optimized)])
        optimized.replace(wasm_file)
    except Exception:
        optimized.unlink(missing_ok=True)
        raise
    after_size = wasm_file.stat().st_size
    return before_size, after_size


def run(
    cmd: list[str],
    cwd: Path = ROOT,
    capture: bool = False,
    env: dict[str, str] | None = None,
) -> subprocess.CompletedProcess[str]:
    print("+", " ".join(cmd), flush=True)
    return subprocess.run(
        cmd,
        cwd=cwd,
        check=True,
        text=True,
        capture_output=capture,
        env=env,
    )


def wasm_build_env() -> dict[str, str]:
    """Returns build environment with `-C target-feature=+simd128` enabled for `wasm32`."""
    env = os.environ.copy()
    existing = env.get("CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS", "").strip()
    if "+simd128" not in existing:
        env["CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS"] = (
            f"{existing} -C target-feature=+simd128".strip()
        )
    return env


def compress_brotli_11(data: bytes) -> bytes | None:
    try:
        import brotli  # type: ignore[import-not-found]

        return brotli.compress(data, quality=11)
    except ImportError:
        pass
    brotli_bin = shutil.which("brotli")
    if brotli_bin:
        proc = subprocess.run(
            [brotli_bin, "-q", "11", "-c"],
            input=data,
            capture_output=True,
            check=True,
        )
        return proc.stdout
    return None


def write_sidecars_and_measure(path: Path) -> dict[str, int | None]:
    raw = path.read_bytes()
    gz = gzip.compress(raw, compresslevel=9, mtime=0)
    br = compress_brotli_11(raw)
    suffix = path.suffix.lower()
    if suffix in COMPRESSIBLE_SUFFIXES:
        # Only emit `.gz` / `.br` sidecars when strictly smaller than the raw payload so
        # already-Brotli assets (like `.woff2`) don't waste disk/transfer bytes on larger sidecars.
        if len(gz) < len(raw):
            path.with_name(path.name + ".gz").write_bytes(gz)
        if br is not None and len(br) < len(raw):
            path.with_name(path.name + ".br").write_bytes(br)
    return {
        "raw": len(raw),
        "gzip9": len(gz),
        "brotli11": len(br) if br is not None else None,
    }


def find_rune_inter_fonts_dir() -> Path:
    """Locates Rune's full web Inter `.ttf` faces from the resolved `rune-text-fonts` crate."""
    base_cmd = [
        "cargo",
        "metadata",
        "--manifest-path",
        str(RUST_DIR / "Cargo.toml"),
        "--format-version",
        "1",
        "--filter-platform",
        "wasm32-unknown-unknown",
    ]
    try:
        meta_stdout = run([*base_cmd, "--offline"], capture=True).stdout
    except subprocess.CalledProcessError:
        meta_stdout = run(base_cmd, capture=True).stdout
    metadata = json.loads(meta_stdout)
    for pkg in metadata.get("packages", []):
        if pkg.get("name") in ("rune-text-fonts", "rune-ui-text-fonts"):
            manifest_path = pkg.get("manifest_path")
            if not manifest_path:
                continue
            web_assets = Path(manifest_path).parent / "assets" / "web"
            if all((web_assets / name).is_file() for name in RUNE_INTER_FONTS):
                return web_assets
    raise FileNotFoundError(
        "Could not locate Rune's full web Inter faces "
        f"({', '.join(RUNE_INTER_FONTS)}) in resolved cargo metadata"
    )


def stage_rune_inter_fonts(bundle_dir: Path) -> dict[str, int]:
    """Stages Rune's full Inter `.ttf` faces beside `gm_web.js` so `embedded-sans` lazy fetches succeed."""
    src_dir = find_rune_inter_fonts_dir()
    staged: dict[str, int] = {}
    for name in RUNE_INTER_FONTS:
        src = src_dir / name
        if not src.is_file():
            raise FileNotFoundError(f"Required Rune Inter font not found: {src}")
        dst = bundle_dir / name
        shutil.copy2(src, dst)
        staged[name] = dst.stat().st_size
    return staged


def stage_web_fonts(fonts_dir: Path) -> dict[str, int]:
    """Stages startup web WOFF2 fonts under `<bundle_hash>/fonts/` for immutable serving."""
    src_dir = ROOT / "assets" / "web" / "fonts"
    staged: dict[str, int] = {}
    for name in STAGED_WEB_FONTS:
        src = src_dir / name
        if not src.is_file():
            raise FileNotFoundError(f"Required startup web font not found: {src}")
        fonts_dir.mkdir(parents=True, exist_ok=True)
        dst = fonts_dir / name
        shutil.copy2(src, dst)
        staged[name] = dst.stat().st_size
    return staged


def generate_scaled_web_apngs(media_dir: Path) -> dict[str, dict[str, int]]:
    """Pre-scales GoodMorning's 1024x1024 desk secretary APNGs to crisp 384x384 web copies.

    Originals under `assets/web/` stay untouched; the scaled copies are staged under
    `<bundle_hash>/media/` so they inherit content-addressed immutable caching across both
    `briefing_server.py` and `briefing_gateway.py`.
    """
    assets_dir = ROOT / "assets" / "web"
    sources = sorted(assets_dir.glob("desk-secretary*-animated.png"))
    if not sources:
        return {}
    try:
        from PIL import Image, ImageSequence  # type: ignore[import-not-found]
    except ImportError as exc:
        raise RuntimeError(
            "Pillow is required to generate 384x384 web APNGs "
            "(run with `--with 'Pillow>=10,<13'`)"
        ) from exc

    media_dir.mkdir(parents=True, exist_ok=True)
    sizes: dict[str, dict[str, int]] = {}
    for src in sources:
        with Image.open(src) as im:
            loop = int(im.info.get("loop", 0) or 0)
            frames = []
            durations = []
            for frame in ImageSequence.Iterator(im):
                durations.append(int(round(frame.info.get("duration", 200))))
                rgba = frame.convert("RGBA")
                if rgba.size != WEB_APNG_SIZE:
                    rgba = rgba.resize(WEB_APNG_SIZE, Image.Resampling.LANCZOS)
                frames.append(rgba)
        if not frames:
            continue
        dst = media_dir / src.name
        frames[0].save(
            dst,
            format="PNG",
            save_all=True,
            append_images=frames[1:],
            duration=durations,
            loop=loop,
            optimize=True,
        )
        sizes[src.name] = {
            "source_raw": src.stat().st_size,
            "scaled_raw": dst.stat().st_size,
            "frames": len(frames),
            "width": WEB_APNG_SIZE[0],
            "height": WEB_APNG_SIZE[1],
        }
    return sizes


def compute_directory_hash(bundle_dir: Path) -> str:
    hasher = hashlib.sha256()
    for path in sorted(p for p in bundle_dir.rglob("*") if p.is_file()):
        rel = path.relative_to(bundle_dir).as_posix()
        hasher.update(rel.encode("utf-8"))
        hasher.update(b"\0")
        hasher.update(path.read_bytes())
        hasher.update(b"\0")
    return hasher.hexdigest()[:16]


def check_no_jspi_or_wgsl() -> None:
    tree = run(
        [
            "cargo",
            "tree",
            "--manifest-path",
            str(RUST_DIR / "Cargo.toml"),
            "-p",
            "gm_web",
            "--target",
            "wasm32-unknown-unknown",
            "--no-default-features",
            "-e",
            "features",
        ],
        capture=True,
    ).stdout

    for forbidden in ('feature "jspi"', "wgsl-compiler"):
        if forbidden in tree:
            raise RuntimeError(
                f"Forbidden wasm32 feature/dependency detected in cargo tree: {forbidden}"
            )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--out",
        type=Path,
        default=RUST_DIR / "web-dist" / "app",
        help="Destination directory for staged gm_web static bundle (default: rust/web-dist/app)",
    )
    parser.add_argument(
        "--profile",
        default="wasm-size",
        help="Cargo profile for wasm32 build (default: wasm-size)",
    )
    parser.add_argument(
        "--skip-build",
        action="store_true",
        help="Reuse existing compiled gm_web.wasm without invoking cargo build",
    )
    parser.add_argument(
        "--no-wasm-opt",
        action="store_true",
        help="Skip wasm-opt optimization even when wasm-opt is available",
    )
    parser.add_argument(
        "--wasm-opt-level",
        choices=("O1", "Oz"),
        default="O1",
        help="wasm-opt preset: O1 (default, shrinks raw + gzip + brotli) or Oz (smallest raw)",
    )
    args = parser.parse_args()

    out_dir = args.out if args.out.is_absolute() else (ROOT / args.out)
    target_dir = Path(os.environ.get("CARGO_TARGET_DIR", str(RUST_DIR / "target")))
    wasm_path = target_dir / "wasm32-unknown-unknown" / args.profile / "gm_web.wasm"

    check_no_jspi_or_wgsl()

    if not args.skip_build:
        build_env = wasm_build_env()
        print(
            "+ CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="
            + build_env["CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS"],
            flush=True,
        )
        run(
            [
                "cargo",
                "build",
                "--manifest-path",
                str(RUST_DIR / "Cargo.toml"),
                "-p",
                "gm_web",
                "--target",
                "wasm32-unknown-unknown",
                "--profile",
                args.profile,
                "--no-default-features",
            ],
            env=build_env,
        )

    if not wasm_path.is_file():
        print(f"ERROR: compiled wasm not found at {wasm_path}", file=sys.stderr)
        return 1

    stage_tmp = out_dir.parent / f".{out_dir.name}.next"
    if stage_tmp.exists():
        shutil.rmtree(stage_tmp)
    raw_bundle = stage_tmp / "_bundle"
    raw_bundle.mkdir(parents=True, exist_ok=True)

    run(
        [
            "wasm-bindgen",
            "--target",
            "web",
            "--out-dir",
            str(raw_bundle),
            str(wasm_path),
        ]
    )

    # Guard strictly against WebAssembly.Suspending (JSPI) in all generated JS glue.
    for js_file in raw_bundle.rglob("*.js"):
        if "Suspending" in js_file.read_text(encoding="utf-8", errors="replace"):
            print(
                f"ERROR: WebAssembly.Suspending (JSPI) detected in {js_file}",
                file=sys.stderr,
            )
            shutil.rmtree(stage_tmp, ignore_errors=True)
            return 1

    wasm_opt_info: dict[str, object]
    wasm_bg = raw_bundle / "gm_web_bg.wasm"
    wasm_opt_bin = find_wasm_opt()
    if args.no_wasm_opt:
        wasm_opt_info = {"applied": False, "reason": "disabled"}
    else:
        if wasm_opt_bin is None:
            wasm_opt_info = {"applied": False, "reason": "not_found"}
        else:
            wasm_opt_flags = WASM_OPT_PROFILES[args.wasm_opt_level]
            before_raw, after_raw = optimize_wasm(wasm_bg, wasm_opt_bin, wasm_opt_flags)
            wasm_opt_info = {
                "applied": True,
                "level": args.wasm_opt_level,
                "flags": wasm_opt_flags,
                "raw_before": before_raw,
                "raw_after": after_raw,
                "raw_saved": before_raw - after_raw,
            }

    simd128_detected = detect_wasm_simd128(wasm_bg, wasm_opt_bin)
    if not args.skip_build and simd128_detected is False:
        shutil.rmtree(stage_tmp, ignore_errors=True)
        raise RuntimeError(
            f"Expected WASM SIMD128 instructions in {wasm_bg}, but none were detected"
        )

    shutil.copy2(WEB_SRC_DIR / "gm_web_bridge.js", raw_bundle / "gm_web_bridge.js")
    shutil.copy2(WEB_SRC_DIR / "gm_web_shell.css", raw_bundle / "gm_web_shell.css")
    inter_font_metrics = stage_rune_inter_fonts(raw_bundle)
    media_metrics = generate_scaled_web_apngs(raw_bundle / "media")
    font_metrics = stage_web_fonts(raw_bundle / "fonts")

    # Content-address the entire bundle (including wasm-bindgen `snippets/...` and pre-scaled
    # 384x384 web APNGs under `media/...`) under one immutable directory `<bundle_hash>/` so every
    # file can safely carry `immutable` caching.
    bundle_hash = compute_directory_hash(raw_bundle)
    bundle_dir = stage_tmp / bundle_hash
    raw_bundle.rename(bundle_dir)

    # Emit build-time precompressed `.br` and `.gz` sidecars for all `.wasm`, `.js`, and `.css`.
    asset_metrics: dict[str, dict[str, int | None]] = {}
    sidecar_count = 0
    for asset_file in sorted(p for p in bundle_dir.rglob("*") if p.is_file()):
        if asset_file.suffix.lower() not in COMPRESSIBLE_SUFFIXES:
            continue
        metrics = write_sidecars_and_measure(asset_file)
        rel = asset_file.relative_to(bundle_dir).as_posix()
        if rel in (
            "gm_web_bg.wasm",
            "gm_web.js",
            "gm_web_bridge.js",
            "gm_web_shell.css",
            *RUNE_INTER_FONTS,
        ):
            asset_metrics[rel] = metrics
        if asset_file.with_name(asset_file.name + ".gz").is_file():
            sidecar_count += 1
        if asset_file.with_name(asset_file.name + ".br").is_file():
            sidecar_count += 1

    html_template = (WEB_SRC_DIR / "index.html").read_text(encoding="utf-8")
    rendered_html = (
        html_template.replace("__GM_WASM_JS__", f"{bundle_hash}/gm_web.js")
        .replace("__GM_WASM_BIN__", f"{bundle_hash}/gm_web_bg.wasm")
        .replace("__GM_BRIDGE_JS__", f"{bundle_hash}/gm_web_bridge.js")
        .replace("__GM_SHELL_CSS__", f"{bundle_hash}/gm_web_shell.css")
    )
    (stage_tmp / "index.html").write_text(rendered_html, encoding="utf-8")

    manifest = {
        "profile": args.profile,
        "bundle_hash": bundle_hash,
        "simd128": simd128_detected,
        "jspi_suspending_count": 0,
        "wasm_opt": wasm_opt_info,
        "assets": {
            name: f"{bundle_hash}/{name}"
            for name in (
                "gm_web_bg.wasm",
                "gm_web.js",
                "gm_web_bridge.js",
                "gm_web_shell.css",
                *RUNE_INTER_FONTS,
            )
        },
        "inter_fonts": {
            name: f"{bundle_hash}/{name}" for name in sorted(inter_font_metrics)
        },
        "media": {
            name: f"{bundle_hash}/media/{name}" for name in sorted(media_metrics)
        },
        "media_sizes": media_metrics,
        "fonts": {
            f"fonts/{name}": f"{bundle_hash}/fonts/{name}"
            for name in sorted(font_metrics)
        },
        "font_sizes": font_metrics,
        "sizes": asset_metrics,
        "precompressed_sidecars": sidecar_count,
    }
    (stage_tmp / "manifest.json").write_text(
        json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )

    if out_dir.exists():
        shutil.rmtree(out_dir)
    stage_tmp.rename(out_dir)

    def fmt(metrics: dict[str, int | None]) -> str:
        br = f"{metrics['brotli11']:,} B" if metrics["brotli11"] is not None else "n/a"
        return (
            f"raw {metrics['raw']:,} B | gzip-9 {metrics['gzip9']:,} B | brotli-11 {br}"
        )

    if wasm_opt_info.get("applied"):
        before_raw = int(wasm_opt_info["raw_before"])
        after_raw = int(wasm_opt_info["raw_after"])
        saved_pct = (
            ((before_raw - after_raw) / before_raw * 100.0) if before_raw else 0.0
        )
        wasm_opt_line = f"-{wasm_opt_info['level']} raw {before_raw:,} B -> {after_raw:,} B (-{saved_pct:.1f}%)"
    else:
        wasm_opt_line = f"skipped ({wasm_opt_info.get('reason', 'unavailable')})"

    media_total_src = sum(m["source_raw"] for m in media_metrics.values())
    media_total_scaled = sum(m["scaled_raw"] for m in media_metrics.values())
    print(
        f"Staged live GoodMorning Web WASM app in {out_dir} (bundle {bundle_hash})\n"
        f"  gm_web_bg.wasm:   {fmt(asset_metrics['gm_web_bg.wasm'])}\n"
        f"  wasm-opt:         {wasm_opt_line}\n"
        f"  gm_web.js:        {fmt(asset_metrics['gm_web.js'])}\n"
        f"  gm_web_bridge.js: {fmt(asset_metrics['gm_web_bridge.js'])}\n"
        f"  Rune Inter TTFs:  {len(inter_font_metrics)} files ({sum(inter_font_metrics.values()):,} B raw)\n"
        f"  384x384 APNGs:    {len(media_metrics)} files ({media_total_src:,} B -> {media_total_scaled:,} B)\n"
        f"  precompressed:    {sidecar_count} .br/.gz sidecars written\n"
        f"  cargo tree guard: OK (0 jspi, 0 wgsl-compiler)\n"
        f"  JSPI glue guard:  OK (0 WebAssembly.Suspending)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
