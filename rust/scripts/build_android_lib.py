#!/usr/bin/env python3
"""Cross-compile `gm_android` (`libgoodmorning_android.so`) for Android ABIs.

Builds 16 KiB page-aligned Android shared libraries (`-C link-arg=-Wl,-z,max-page-size=16384`),
strips unwind tables on `android-release` (`-C force-unwind-tables=no`, safe under `panic = "abort"`),
stages outputs into `android/app/src/main/jniLibs/<abi>/libgoodmorning_android.so`, and verifies
ELF `PT_LOAD` `0x4000` alignment and exported `JNI_OnLoad` via NDK `llvm-readelf`.
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
MANIFEST = REPO_ROOT / "rust" / "Cargo.toml"
JNILIBS_DIR = REPO_ROOT / "android" / "app" / "src" / "main" / "jniLibs"

ABI_SPECS = {
    "arm64-v8a": (
        "aarch64-linux-android",
        "AARCH64_LINUX_ANDROID",
        "aarch64_linux_android",
        "aarch64-linux-android",
    ),
    "x86_64": (
        "x86_64-linux-android",
        "X86_64_LINUX_ANDROID",
        "x86_64_linux_android",
        "x86_64-linux-android",
    ),
}


def resolve_ndk() -> Path:
    for var in ("ANDROID_NDK_HOME", "ANDROID_NDK_ROOT"):
        val = os.environ.get(var)
        if val and Path(val).is_dir():
            return Path(val)
    for var in ("ANDROID_HOME", "ANDROID_SDK_ROOT"):
        val = os.environ.get(var)
        if val:
            ndk_root = Path(val) / "ndk"
            if ndk_root.is_dir():
                versions = sorted(p for p in ndk_root.iterdir() if p.is_dir())
                if versions:
                    return versions[-1]
    raise SystemExit("Android NDK not found; set ANDROID_NDK_HOME or ANDROID_HOME.")


def resolve_llvm_bin(ndk: Path) -> Path:
    for host in ("linux-x86_64", "darwin-arm64", "darwin-x86_64"):
        candidate = ndk / "toolchains" / "llvm" / "prebuilt" / host / "bin"
        if candidate.is_dir():
            return candidate
    raise SystemExit(f"NDK LLVM toolchain not found under {ndk}")


def verify_load_alignment(phdrs_text: str, min_align: int = 0x4000) -> list[int]:
    """Parse every PT_LOAD segment from `readelf -l` output and verify Align >= min_align (power of 2)."""
    lines = phdrs_text.splitlines()
    aligns: list[int] = []
    i = 0
    while i < len(lines):
        stripped = lines[i].strip()
        if stripped.startswith("Section to Segment mapping"):
            break
        parts = stripped.split()
        if parts and parts[0] == "LOAD":
            # Handle both `-W` single-line output and 2-line wrapped 64-bit readelf output.
            if len(parts) == 4 and i + 1 < len(lines):
                parts = parts + lines[i + 1].split()
                i += 1
            if len(parts) < 7:
                raise ValueError(
                    f"Malformed PT_LOAD entry in readelf output: {stripped!r}"
                )
            align_token = parts[-1]
            try:
                align = int(align_token, 0)
            except ValueError as exc:
                raise ValueError(
                    f"Unparseable PT_LOAD Align {align_token!r} in readelf output: {stripped!r}"
                ) from exc
            if align < min_align or align <= 0 or (align & (align - 1)) != 0:
                raise ValueError(
                    f"PT_LOAD segment #{len(aligns)} has invalid Align {hex(align)} "
                    f"(expected power of 2 >= {hex(min_align)})"
                )
            aligns.append(align)
        i += 1

    if not aligns:
        raise ValueError("No PT_LOAD segments found in readelf -l output")
    return aligns


def verify_exported_symbol(dynsyms_text: str, symbol: str) -> None:
    """Verify `symbol` is an exact, defined, non-LOCAL exported function in `readelf --dyn-syms`."""
    for line in dynsyms_text.splitlines():
        parts = line.split()
        if len(parts) < 8:
            continue
        sym_type, bind, vis, ndx, name = (
            parts[3],
            parts[4],
            parts[5],
            parts[6],
            parts[7],
        )
        base_name = name.split("@", 1)[0]
        if (
            base_name == symbol
            and ndx != "UND"
            and bind in {"GLOBAL", "WEAK"}
            and vis == "DEFAULT"
            and sym_type in {"FUNC", "IFUNC"}
        ):
            return
    raise ValueError(f"Symbol {symbol!r} is not exported as a defined global function")


def verify_shared_library(so_path: Path, readelf_bin: Path) -> None:
    """Verify ELF PT_LOAD 16 KiB alignment and exact exported JNI_OnLoad symbol."""
    phdrs = subprocess.check_output(
        [str(readelf_bin), "-l", "-W", str(so_path)], text=True
    )
    try:
        verify_load_alignment(phdrs)
    except ValueError as exc:
        raise SystemExit(f"ERROR: {so_path}: {exc}") from exc
    dynsyms = subprocess.check_output(
        [str(readelf_bin), "--dyn-syms", str(so_path)], text=True
    )
    try:
        verify_exported_symbol(dynsyms, "JNI_OnLoad")
    except ValueError as exc:
        raise SystemExit(f"ERROR: {so_path}: {exc}") from exc


def build_abi(
    abi: str, profile: str, api_level: int, llvm_bin: Path, target_dir: Path
) -> Path:
    if abi not in ABI_SPECS:
        raise SystemExit(f"Unsupported ABI '{abi}' (expected: {', '.join(ABI_SPECS)})")
    triple, triple_upper, triple_under, clang_prefix = ABI_SPECS[abi]
    linker = llvm_bin / f"{clang_prefix}{api_level}-clang"
    cxx = llvm_bin / f"{clang_prefix}{api_level}-clang++"
    ar = llvm_bin / "llvm-ar"
    strip_bin = llvm_bin / "llvm-strip"
    readelf_bin = llvm_bin / "llvm-readelf"

    if not linker.is_file():
        raise SystemExit(f"NDK clang linker missing at {linker}")
    if not readelf_bin.is_file():
        raise SystemExit(f"NDK llvm-readelf missing at {readelf_bin}")

    rustflags = ["-C", "link-arg=-Wl,-z,max-page-size=16384"]
    if profile == "android-release":
        # `android-release` uses `panic = "abort"`, so omitting `.eh_frame` unwind tables
        # significantly trims `.so` size while keeping 16 KiB alignment and JNI exports intact.
        rustflags.extend(["-C", "force-unwind-tables=no"])

    env = os.environ.copy()
    env[f"CARGO_TARGET_{triple_upper}_LINKER"] = str(linker)
    env[f"CARGO_TARGET_{triple_upper}_RUSTFLAGS"] = " ".join(rustflags)
    env[f"CC_{triple_under}"] = str(linker)
    env[f"CXX_{triple_under}"] = str(cxx)
    env[f"AR_{triple_under}"] = str(ar)

    print(f"==> Building gm_android ({abi} / {triple}, profile={profile})", flush=True)
    cmd = [
        "cargo",
        "build",
        "--manifest-path",
        str(MANIFEST),
        "-p",
        "gm_android",
        "--target",
        triple,
        "--profile",
        profile,
        "--target-dir",
        str(target_dir),
    ]
    subprocess.run(cmd, env=env, check=True)

    profile_dir = "debug" if profile == "dev" else profile
    raw_so = target_dir / triple / profile_dir / "libgoodmorning_android.so"
    if not raw_so.is_file():
        raise SystemExit(f"Expected compiled shared library at {raw_so}")

    dst_dir = JNILIBS_DIR / abi
    dst_dir.mkdir(parents=True, exist_ok=True)
    dst_so = dst_dir / "libgoodmorning_android.so"
    tmp_so = dst_dir / f".{dst_so.name}.{os.getpid()}.tmp"
    try:
        shutil.copy2(raw_so, tmp_so)
        if profile == "dev" and strip_bin.is_file():
            subprocess.run([str(strip_bin), "--strip-debug", str(tmp_so)], check=True)
        verify_shared_library(tmp_so, readelf_bin)
        os.replace(tmp_so, dst_so)
    except BaseException:
        tmp_so.unlink(missing_ok=True)
        raise

    size_mib = dst_so.stat().st_size / (1024 * 1024)
    print(f"    Staged {dst_so} ({size_mib:.2f} MiB)", flush=True)
    return dst_so


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--profile",
        default="android-release",
        help="Cargo profile (default: android-release)",
    )
    parser.add_argument(
        "--abi", default="arm64-v8a", help="Comma-separated ABIs (default: arm64-v8a)"
    )
    parser.add_argument(
        "--api", type=int, default=int(os.environ.get("ANDROID_API_LEVEL", "26"))
    )
    args = parser.parse_args(argv)

    ndk = resolve_ndk()
    llvm_bin = resolve_llvm_bin(ndk)
    target_dir = Path(
        os.environ.get("CARGO_TARGET_DIR") or (REPO_ROOT / "rust" / "target")
    )

    for abi in [a.strip() for a in args.abi.split(",") if a.strip()]:
        build_abi(abi, args.profile, args.api, llvm_bin, target_dir)
    return 0


if __name__ == "__main__":
    sys.exit(main())
