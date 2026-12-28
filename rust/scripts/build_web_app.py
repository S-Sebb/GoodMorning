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
import ctypes
import gzip
import hashlib
import io
import json
import os
import posixpath
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RUST_DIR = ROOT / "rust"
WEB_SRC_DIR = RUST_DIR / "crates" / "gm_web" / "web"

# Skip already-compressed formats such as `.woff2` (Brotli-native) and `.png`.
COMPRESSIBLE_SUFFIXES = {".wasm", ".js", ".css", ".ttf"}
STAGED_WEB_FONTS = ("ebgaramond-regular.woff2",)
RUNE_INTER_FONTS = ("Inter-Regular.ttf", "Inter-Medium.ttf", "Inter-SemiBold.ttf")
WEB_APNG_SIZE = (384, 384)
BUNDLE_HASH_RE = re.compile(r"^[0-9a-f]{16}$")
_STATIC_SNIPPET_IMPORT_RE = re.compile(
    r"""(?:^|[\r\n;])\s*import\s+(?:[^'"]*\s+from\s+)?['"](\./snippets/[A-Za-z0-9_./-]+\.js)['"]"""
)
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
        # Only emit `.gz` / `.br` sidecars when strictly smaller than the raw payload.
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


def compute_file_hash(path: Path) -> str:
    """Returns the 16-hex SHA-256 content hash for a single static asset file."""
    return hashlib.sha256(path.read_bytes()).hexdigest()[:16]


def compute_bytes_hash(data: bytes) -> str:
    """Returns the 16-hex SHA-256 content hash for raw asset bytes."""
    return hashlib.sha256(data).hexdigest()[:16]


def _validate_shared_rel_path(rel_path: str) -> str:
    normalized = rel_path.strip().lstrip("/")
    if (
        not normalized
        or "\\" in normalized
        or ".." in normalized.split("/")
        or normalized.endswith("/")
    ):
        raise ValueError(f"Unsafe shared asset relative path: {rel_path!r}")
    return normalized


def stage_shared_bytes(
    data: bytes, rel_path: str, shared_root: Path
) -> tuple[str, Path]:
    """Stages deploy-invariant bytes at `shared/<sha16>/<rel_path>` and returns `(manifest_rel, path)`."""
    normalized = _validate_shared_rel_path(rel_path)
    sha16 = compute_bytes_hash(data)
    dst = shared_root / sha16 / normalized
    dst.parent.mkdir(parents=True, exist_ok=True)
    dst.write_bytes(data)
    return f"shared/{sha16}/{normalized}", dst


def stage_shared_file(
    src: Path, rel_path: str, shared_root: Path
) -> tuple[str, Path, int]:
    """Stages a deploy-invariant file at `shared/<sha16>/<rel_path>`."""
    data = src.read_bytes()
    manifest_rel, dst = stage_shared_bytes(data, rel_path, shared_root)
    return manifest_rel, dst, len(data)


def stage_web_fonts(
    shared_root: Path,
) -> tuple[dict[str, str], dict[str, int]]:
    """Stages startup web WOFF2 fonts under `shared/<sha16>/fonts/` for deploy-invariant immutable caching."""
    src_dir = ROOT / "assets" / "web" / "fonts"
    staged_paths: dict[str, str] = {}
    staged_sizes: dict[str, int] = {}
    for name in STAGED_WEB_FONTS:
        src = src_dir / name
        if not src.is_file():
            raise FileNotFoundError(f"Required startup web font not found: {src}")
        rel_key = f"fonts/{name}"
        manifest_rel, _dst, size = stage_shared_file(src, rel_key, shared_root)
        staged_paths[rel_key] = manifest_rel
        staged_sizes[name] = size
    return staged_paths, staged_sizes


def generate_scaled_web_apngs(
    shared_root: Path,
) -> tuple[dict[str, str], dict[str, dict[str, int]]]:
    """Pre-scales GoodMorning's 1024x1024 desk secretary APNGs to crisp 384x384 web copies.

    Originals under `assets/web/` stay untouched; each scaled copy is staged under
    `shared/<sha16>/media/<name>` so unchanged APNGs survive Rust/JS deploys in browser
    and Service Worker caches without re-downloading.
    """
    assets_dir = ROOT / "assets" / "web"
    sources = sorted(assets_dir.glob("desk-secretary*-animated.png"))
    if not sources:
        return {}, {}
    try:
        from PIL import Image, ImageSequence  # type: ignore[import-not-found]
    except ImportError as exc:
        raise RuntimeError(
            "Pillow is required to generate 384x384 web APNGs "
            "(run with `--with 'Pillow>=10,<13'`)"
        ) from exc

    media_paths: dict[str, str] = {}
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
        buf = io.BytesIO()
        frames[0].save(
            buf,
            format="PNG",
            save_all=True,
            append_images=frames[1:],
            duration=durations,
            loop=loop,
            optimize=True,
        )
        encoded = buf.getvalue()
        manifest_rel, _dst = stage_shared_bytes(
            encoded, f"media/{src.name}", shared_root
        )
        media_paths[src.name] = manifest_rel
        sizes[src.name] = {
            "source_raw": src.stat().st_size,
            "scaled_raw": len(encoded),
            "frames": len(frames),
            "width": WEB_APNG_SIZE[0],
            "height": WEB_APNG_SIZE[1],
        }
    return media_paths, sizes


def prune_dead_dts_files(bundle_dir: Path) -> list[str]:
    """Removes TypeScript `.d.ts` declaration files emitted by wasm-bindgen (unused at runtime)."""
    removed: list[str] = []
    for path in sorted(bundle_dir.rglob("*.d.ts")):
        if path.is_file() or path.is_symlink():
            removed.append(path.relative_to(bundle_dir).as_posix())
            path.unlink()
    return removed


def extract_static_snippet_imports(gm_web_js_text: str, bundle_dir: Path) -> list[str]:
    """Parses static `./snippets/...js` ES imports from `gm_web.js` that exist inside `bundle_dir`."""
    found: list[str] = []
    seen: set[str] = set()
    root = bundle_dir.resolve()
    for match in _STATIC_SNIPPET_IMPORT_RE.finditer(gm_web_js_text):
        normalized = posixpath.normpath(match.group(1)).lstrip("./")
        if (
            not normalized.startswith("snippets/")
            or ".." in normalized.split("/")
            or normalized in seen
        ):
            continue
        candidate = bundle_dir / normalized
        if candidate.is_symlink() or not candidate.is_file():
            continue
        try:
            candidate.resolve().relative_to(root)
        except ValueError:
            continue
        seen.add(normalized)
        found.append(normalized)
    return found


def inject_snippet_modulepreloads(
    rendered_html: str, bundle_hash: str, snippet_imports: list[str]
) -> str:
    """Emits `<link rel="modulepreload">` tags for static snippet imports to avoid a critical-path RTT."""
    tags = []
    for rel in snippet_imports:
        href = f"/rune-app/{bundle_hash}/{rel}"
        if href in rendered_html:
            continue
        tags.append(f'  <link rel="modulepreload" href="{href}" />')
    if not tags:
        return rendered_html
    block = "\n".join(tags)
    anchor = f'<link rel="modulepreload" href="/rune-app/{bundle_hash}/gm_web.js" />'
    if anchor in rendered_html:
        return rendered_html.replace(anchor, f"{anchor}\n{block}", 1)
    if "</head>" in rendered_html:
        return rendered_html.replace("</head>", f"{block}\n</head>", 1)
    return rendered_html + "\n" + block


def compute_directory_hash(bundle_dir: Path) -> str:
    hasher = hashlib.sha256()
    for path in sorted(
        p for p in bundle_dir.rglob("*") if p.is_file() and not p.name.endswith(".d.ts")
    ):
        rel = path.relative_to(bundle_dir).as_posix()
        hasher.update(rel.encode("utf-8"))
        hasher.update(b"\0")
        hasher.update(path.read_bytes())
        hasher.update(b"\0")
    return hasher.hexdigest()[:16]


def _copy_dir_no_symlinks(src: Path, dst: Path) -> None:
    dst.mkdir(parents=True, exist_ok=True)
    for root, dirs, files in os.walk(src, followlinks=False):
        root_path = Path(root)
        rel_root = root_path.relative_to(src)
        dirs[:] = [d for d in dirs if not (root_path / d).is_symlink()]
        target_root = dst / rel_root
        target_root.mkdir(parents=True, exist_ok=True)
        for name in files:
            src_file = root_path / name
            if src_file.is_symlink() or not src_file.is_file():
                continue
            shutil.copy2(src_file, target_root / name)


def retain_prior_bundle_dir(
    out_dir: Path, stage_tmp: Path, current_bundle_hash: str
) -> str | None:
    """Retains at most ONE prior `<bundle_hash>/` directory from `out_dir` inside `stage_tmp`
    so open tabs lazily fetching old chunks don't 404 mid-deploy (never recursing across builds)."""
    if not out_dir.is_dir() or out_dir.is_symlink():
        return None
    manifest_path = out_dir / "manifest.json"
    if not manifest_path.is_file() or manifest_path.is_symlink():
        return None
    try:
        prev_manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    if not isinstance(prev_manifest, dict):
        return None
    candidate = prev_manifest.get("bundle_hash")
    if candidate == current_bundle_hash:
        candidate = prev_manifest.get("previous_bundle_hash")
    if (
        not isinstance(candidate, str)
        or not BUNDLE_HASH_RE.fullmatch(candidate)
        or candidate == current_bundle_hash
    ):
        return None
    prev_dir = out_dir / candidate
    if not prev_dir.is_dir() or prev_dir.is_symlink():
        return None
    target_dir = stage_tmp / candidate
    if target_dir.exists():
        return None
    _copy_dir_no_symlinks(prev_dir, target_dir)
    return candidate


def _atomic_exchange_dirs(src: Path, dst: Path) -> bool:
    """Atomically exchanges two existing directories on Linux via `renameat2(RENAME_EXCHANGE)`."""
    if not sys.platform.startswith("linux"):
        return False
    try:
        libc = ctypes.CDLL(None, use_errno=True)
        renameat2 = getattr(libc, "renameat2", None)
        if renameat2 is None:
            return False
        renameat2.argtypes = [
            ctypes.c_int,
            ctypes.c_char_p,
            ctypes.c_int,
            ctypes.c_char_p,
            ctypes.c_uint,
        ]
        renameat2.restype = ctypes.c_int
        at_fdcwd = -100
        rename_exchange = 2
        return (
            renameat2(
                at_fdcwd,
                os.fsencode(src),
                at_fdcwd,
                os.fsencode(dst),
                rename_exchange,
            )
            == 0
        )
    except OSError:
        return False


def publish_staged_dir(stage_tmp: Path, out_dir: Path, bundle_hash: str) -> str | None:
    """Publishes `stage_tmp` to `out_dir` cleanly with at most 1 prior `<bundle_hash>/` retained."""
    os.chmod(stage_tmp, 0o755)
    retained = retain_prior_bundle_dir(out_dir, stage_tmp, bundle_hash)
    if retained is not None:
        manifest_file = stage_tmp / "manifest.json"
        if manifest_file.is_file():
            try:
                manifest = json.loads(manifest_file.read_text(encoding="utf-8"))
                if isinstance(manifest, dict):
                    manifest["previous_bundle_hash"] = retained
                    manifest_file.write_text(
                        json.dumps(manifest, indent=2, sort_keys=True) + "\n",
                        encoding="utf-8",
                    )
            except (OSError, ValueError):
                pass
    if not out_dir.exists():
        stage_tmp.rename(out_dir)
        return retained
    if _atomic_exchange_dirs(stage_tmp, out_dir):
        shutil.rmtree(stage_tmp, ignore_errors=True)
        return retained
    backup_dir = out_dir.with_name(
        f".{out_dir.name}.bak-{os.getpid()}-{secrets.token_hex(4)}"
    )
    out_dir.rename(backup_dir)
    published = False
    restored = False
    try:
        stage_tmp.rename(out_dir)
        published = True
    except BaseException:
        if backup_dir.exists() and not out_dir.exists():
            try:
                backup_dir.rename(out_dir)
                restored = True
            except OSError as restore_error:
                print(
                    f"ERROR: failed to restore {out_dir} from {backup_dir}: {restore_error}",
                    file=sys.stderr,
                )
        raise
    finally:
        if published or restored:
            shutil.rmtree(backup_dir, ignore_errors=True)
    return retained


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

    out_dir.parent.mkdir(parents=True, exist_ok=True)
    stage_tmp = Path(
        tempfile.mkdtemp(
            prefix=f".{out_dir.name}.next-{os.getpid()}-", dir=out_dir.parent
        )
    )
    os.chmod(stage_tmp, 0o755)
    try:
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

        # Exclude dead TypeScript declaration files from bundle contents and hash computation.
        prune_dead_dts_files(raw_bundle)

        # Guard strictly against WebAssembly.Suspending (JSPI) in all generated JS glue.
        for js_file in raw_bundle.rglob("*.js"):
            if "Suspending" in js_file.read_text(encoding="utf-8", errors="replace"):
                print(
                    f"ERROR: WebAssembly.Suspending (JSPI) detected in {js_file}",
                    file=sys.stderr,
                )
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
                before_raw, after_raw = optimize_wasm(
                    wasm_bg, wasm_opt_bin, wasm_opt_flags
                )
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
            raise RuntimeError(
                f"Expected WASM SIMD128 instructions in {wasm_bg}, but none were detected"
            )

        shutil.copy2(WEB_SRC_DIR / "gm_web_bridge.js", raw_bundle / "gm_web_bridge.js")
        shutil.copy2(WEB_SRC_DIR / "gm_web_shell.css", raw_bundle / "gm_web_shell.css")
        inter_font_metrics = stage_rune_inter_fonts(raw_bundle)

        # Content-address deploy-variant bundle files (WASM, JS, bridge, CSS, wasm-bindgen
        # `snippets/...`, and Rune's relative-fetched `Inter-*.ttf` faces) under `<bundle_hash>/`,
        # while deploy-invariant shared fonts and scaled 384x384 APNGs live under per-file
        # `shared/<sha16>/...` so unchanged assets stay cached across version updates.
        bundle_hash = compute_directory_hash(raw_bundle)
        bundle_dir = stage_tmp / bundle_hash
        raw_bundle.rename(bundle_dir)

        shared_root = stage_tmp / "shared"
        media_paths, media_metrics = generate_scaled_web_apngs(shared_root)
        font_paths, font_metrics = stage_web_fonts(shared_root)
        shared_entries: dict[str, str] = {}
        shared_entries.update(media_paths)
        shared_entries.update(font_paths)

        # Emit build-time precompressed `.br` and `.gz` sidecars for compressible assets
        # (`.wasm`, `.js`, `.css`, `.ttf`; never `.woff2` or `.png`).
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
        if shared_root.is_dir():
            for shared_file in sorted(p for p in shared_root.rglob("*") if p.is_file()):
                if shared_file.suffix.lower() not in COMPRESSIBLE_SUFFIXES:
                    continue
                write_sidecars_and_measure(shared_file)
                if shared_file.with_name(shared_file.name + ".gz").is_file():
                    sidecar_count += 1
                if shared_file.with_name(shared_file.name + ".br").is_file():
                    sidecar_count += 1

        snippet_rel_paths = (
            sorted(
                f"{bundle_hash}/{p.relative_to(bundle_dir).as_posix()}"
                for p in (bundle_dir / "snippets").rglob("*.js")
                if p.is_file()
            )
            if (bundle_dir / "snippets").is_dir()
            else []
        )
        gm_web_js_text = (bundle_dir / "gm_web.js").read_text(encoding="utf-8")
        static_snippet_imports = extract_static_snippet_imports(
            gm_web_js_text, bundle_dir
        )

        html_template = (WEB_SRC_DIR / "index.html").read_text(encoding="utf-8")
        rendered_html = (
            html_template.replace("__GM_BUNDLE_HASH__", bundle_hash)
            .replace("__GM_WASM_JS__", f"{bundle_hash}/gm_web.js")
            .replace("__GM_WASM_BIN__", f"{bundle_hash}/gm_web_bg.wasm")
            .replace("__GM_BRIDGE_JS__", f"{bundle_hash}/gm_web_bridge.js")
            .replace("__GM_SHELL_CSS__", f"{bundle_hash}/gm_web_shell.css")
        )
        rendered_html = inject_snippet_modulepreloads(
            rendered_html, bundle_hash, static_snippet_imports
        )
        (stage_tmp / "index.html").write_text(rendered_html, encoding="utf-8")
        boot_guard_src = WEB_SRC_DIR / "boot_guard.js"
        if boot_guard_src.is_file():
            boot_guard_dst = stage_tmp / "boot-guard.js"
            shutil.copy2(boot_guard_src, boot_guard_dst)
            write_sidecars_and_measure(boot_guard_dst)
            if boot_guard_dst.with_name(boot_guard_dst.name + ".gz").is_file():
                sidecar_count += 1
            if boot_guard_dst.with_name(boot_guard_dst.name + ".br").is_file():
                sidecar_count += 1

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
            "snippets": snippet_rel_paths,
            "inter_fonts": {
                name: f"{bundle_hash}/{name}" for name in sorted(inter_font_metrics)
            },
            "shared": dict(sorted(shared_entries.items())),
            "media": dict(sorted(media_paths.items())),
            "media_sizes": media_metrics,
            "fonts": dict(sorted(font_paths.items())),
            "font_sizes": font_metrics,
            "sizes": asset_metrics,
            "precompressed_sidecars": sidecar_count,
        }
        (stage_tmp / "manifest.json").write_text(
            json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8"
        )

        publish_staged_dir(stage_tmp, out_dir, bundle_hash)
    finally:
        if stage_tmp.exists():
            shutil.rmtree(stage_tmp, ignore_errors=True)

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
