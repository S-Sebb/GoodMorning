#!/usr/bin/env python3
"""Build and stage GoodMorning's live Web WASM app (`gm_web`) into a static folder.

Builds `gm_web` for `wasm32-unknown-unknown` (`--profile wasm-size --no-default-features`),
verifies ZERO `jspi` and ZERO `wgsl-compiler` in `cargo tree`, runs `wasm-bindgen --target web`,
enforces ZERO `WebAssembly.Suspending` in generated JS glue, emits content-hashed immutable
assets alongside unhashed copies + `index.html` + `manifest.json`, and prints exact
raw / gzip-9 / brotli-11 sizes.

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


def sha256_16(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()[:16]


def brotli_size_11(data: bytes) -> int | None:
    try:
        import brotli  # type: ignore[import-not-found]

        return len(brotli.compress(data, quality=11))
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
        return len(proc.stdout)
    return None


def measure_sizes(path: Path) -> dict[str, int | None]:
    raw = path.read_bytes()
    gz = gzip.compress(raw, compresslevel=9, mtime=0)
    br = brotli_size_11(raw)
    return {
        "raw": len(raw),
        "gzip9": len(gz),
        "brotli11": br,
    }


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
    stage_tmp.mkdir(parents=True, exist_ok=True)

    run(
        [
            "wasm-bindgen",
            "--target",
            "web",
            "--out-dir",
            str(stage_tmp),
            str(wasm_path),
        ]
    )

    # Guard strictly against WebAssembly.Suspending (JSPI) in all generated JS glue.
    for js_file in stage_tmp.rglob("*.js"):
        if "Suspending" in js_file.read_text(encoding="utf-8", errors="replace"):
            print(
                f"ERROR: WebAssembly.Suspending (JSPI) detected in {js_file}",
                file=sys.stderr,
            )
            shutil.rmtree(stage_tmp, ignore_errors=True)
            return 1

    shutil.copy2(WEB_SRC_DIR / "gm_web_bridge.js", stage_tmp / "gm_web_bridge.js")
    shutil.copy2(WEB_SRC_DIR / "gm_web_shell.css", stage_tmp / "gm_web_shell.css")

    # Emit content-hashed immutable copies (`<stem>.<sha256-16>.<ext>`) alongside unhashed names.
    hashed_names: dict[str, str] = {}
    asset_metrics: dict[str, dict[str, int | None]] = {}
    for filename in (
        "gm_web_bg.wasm",
        "gm_web.js",
        "gm_web_bridge.js",
        "gm_web_shell.css",
    ):
        src = stage_tmp / filename
        digest = sha256_16(src.read_bytes())
        stem, suffix = filename.rsplit(".", 1)
        hashed = f"{stem}.{digest}.{suffix}"
        shutil.copy2(src, stage_tmp / hashed)
        hashed_names[filename] = hashed
        asset_metrics[filename] = measure_sizes(src)

    html_template = (WEB_SRC_DIR / "index.html").read_text(encoding="utf-8")
    rendered_html = (
        html_template.replace("__GM_WASM_JS__", hashed_names["gm_web.js"])
        .replace("__GM_WASM_BIN__", hashed_names["gm_web_bg.wasm"])
        .replace("__GM_BRIDGE_JS__", hashed_names["gm_web_bridge.js"])
        .replace("__GM_SHELL_CSS__", hashed_names["gm_web_shell.css"])
    )
    (stage_tmp / "index.html").write_text(rendered_html, encoding="utf-8")

    manifest = {
        "profile": args.profile,
        "jspi_suspending_count": 0,
        "assets": hashed_names,
        "sizes": asset_metrics,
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
        f"Staged live GoodMorning Web WASM app in {out_dir}\n"
        f"  gm_web_bg.wasm ({hashed_names['gm_web_bg.wasm']}): {fmt(asset_metrics['gm_web_bg.wasm'])}\n"
        f"  gm_web.js      ({hashed_names['gm_web.js']}): {fmt(asset_metrics['gm_web.js'])}\n"
        f"  gm_web_bridge  ({hashed_names['gm_web_bridge.js']}): {fmt(asset_metrics['gm_web_bridge.js'])}\n"
        f"  cargo tree guard: OK (0 jspi, 0 wgsl-compiler)\n"
        f"  JSPI glue guard:  OK (0 WebAssembly.Suspending)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
