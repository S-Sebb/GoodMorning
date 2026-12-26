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

COMPRESSIBLE_SUFFIXES = {".wasm", ".js", ".css"}


def run(
    cmd: list[str], cwd: Path = ROOT, capture: bool = False
) -> subprocess.CompletedProcess[str]:
    print("+", " ".join(cmd), flush=True)
    return subprocess.run(
        cmd,
        cwd=cwd,
        check=True,
        text=True,
        capture_output=capture,
    )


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
    if path.suffix.lower() in COMPRESSIBLE_SUFFIXES:
        if len(gz) < len(raw):
            path.with_name(path.name + ".gz").write_bytes(gz)
        if br is not None and len(br) < len(raw):
            path.with_name(path.name + ".br").write_bytes(br)
    return {
        "raw": len(raw),
        "gzip9": len(gz),
        "brotli11": len(br) if br is not None else None,
    }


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
    args = parser.parse_args()

    out_dir = args.out if args.out.is_absolute() else (ROOT / args.out)
    target_dir = Path(os.environ.get("CARGO_TARGET_DIR", str(RUST_DIR / "target")))
    wasm_path = target_dir / "wasm32-unknown-unknown" / args.profile / "gm_web.wasm"

    check_no_jspi_or_wgsl()

    if not args.skip_build:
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
            ]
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

    shutil.copy2(WEB_SRC_DIR / "gm_web_bridge.js", raw_bundle / "gm_web_bridge.js")
    shutil.copy2(WEB_SRC_DIR / "gm_web_shell.css", raw_bundle / "gm_web_shell.css")

    # Content-address the entire bundle (including wasm-bindgen `snippets/...`) under one
    # immutable directory `<bundle_hash>/` so every file can safely carry `immutable` caching.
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
        "jspi_suspending_count": 0,
        "assets": {
            name: f"{bundle_hash}/{name}"
            for name in (
                "gm_web_bg.wasm",
                "gm_web.js",
                "gm_web_bridge.js",
                "gm_web_shell.css",
            )
        },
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

    print(
        f"Staged live GoodMorning Web WASM app in {out_dir} (bundle {bundle_hash})\n"
        f"  gm_web_bg.wasm:   {fmt(asset_metrics['gm_web_bg.wasm'])}\n"
        f"  gm_web.js:        {fmt(asset_metrics['gm_web.js'])}\n"
        f"  gm_web_bridge.js: {fmt(asset_metrics['gm_web_bridge.js'])}\n"
        f"  precompressed:    {sidecar_count} .br/.gz sidecars written\n"
        f"  cargo tree guard: OK (0 jspi, 0 wgsl-compiler)\n"
        f"  JSPI glue guard:  OK (0 WebAssembly.Suspending)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
