#!/usr/bin/env python3
"""Build and stage the Phase 0 Rune Web WASM spike (`gm_spike`) into a static folder.

Builds `gm_spike` for `wasm32-unknown-unknown` (`--profile wasm-size --no-default-features`,
zero `jspi`), runs `wasm-bindgen --target web`, verifies zero `WebAssembly.Suspending` glue,
and stages `index.html`, WOFF2 fonts, and required spike media assets.

Usage:
  python3 rust/scripts/stage_web_spike.py --out rust/web-dist
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RUST_DIR = ROOT / "rust"
SPIKE_WEB_HTML = RUST_DIR / "crates" / "gm_spike" / "web" / "index.html"
ASSETS_WEB = ROOT / "assets" / "web"

SPIKE_MEDIA_FILES = [
    "desk-secretary-day-animated.png",
    "icons/desk-person-woman.png",
    "icons/desk-morning.svg",
    "starry-sky.svg",
]


def run(cmd: list[str], cwd: Path = ROOT) -> None:
    print("+", " ".join(cmd), flush=True)
    subprocess.run(cmd, cwd=cwd, check=True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--out",
        type=Path,
        default=RUST_DIR / "web-dist",
        help="Destination directory for staged static web spike (default: rust/web-dist)",
    )
    parser.add_argument(
        "--profile",
        default="wasm-size",
        help="Cargo profile for wasm32 build (default: wasm-size)",
    )
    parser.add_argument(
        "--skip-build",
        action="store_true",
        help="Reuse existing compiled gm_spike.wasm without invoking cargo build",
    )
    args = parser.parse_args()

    out_dir = args.out if args.out.is_absolute() else (ROOT / args.out)
    target_dir = Path(os.environ.get("CARGO_TARGET_DIR", str(RUST_DIR / "target")))
    wasm_path = target_dir / "wasm32-unknown-unknown" / args.profile / "gm_spike.wasm"

    if not args.skip_build:
        run(
            [
                "cargo",
                "build",
                "--manifest-path",
                str(RUST_DIR / "Cargo.toml"),
                "-p",
                "gm_spike",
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

    if out_dir.exists():
        shutil.rmtree(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    run(
        [
            "wasm-bindgen",
            "--target",
            "web",
            "--out-dir",
            str(out_dir),
            str(wasm_path),
        ]
    )

    # Guard against JSPI regression in generated glue.
    for js_file in out_dir.rglob("*.js"):
        if "Suspending" in js_file.read_text(encoding="utf-8", errors="replace"):
            print(
                f"ERROR: WebAssembly.Suspending (JSPI) detected in {js_file}",
                file=sys.stderr,
            )
            return 1

    shutil.copy2(SPIKE_WEB_HTML, out_dir / "index.html")

    fonts_out = out_dir / "fonts"
    fonts_out.mkdir(parents=True, exist_ok=True)
    for woff2 in sorted((ASSETS_WEB / "fonts").glob("*.woff2")):
        shutil.copy2(woff2, fonts_out / woff2.name)

    assets_out = out_dir / "assets"
    for rel in SPIKE_MEDIA_FILES:
        src = ASSETS_WEB / rel
        dst = assets_out / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst)

    bg_wasm = out_dir / "gm_spike_bg.wasm"
    glue_js = out_dir / "gm_spike.js"
    print(
        f"Staged Web WASM spike in {out_dir}\n"
        f"  gm_spike_bg.wasm: {bg_wasm.stat().st_size:,} B\n"
        f"  gm_spike.js:      {glue_js.stat().st_size:,} B\n"
        f"  JSPI guard:       OK (0 WebAssembly.Suspending)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
