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
    shutil.copy2(raw_so, dst_so)

    if profile == "dev" and strip_bin.is_file():
        subprocess.run([str(strip_bin), "--strip-debug", str(dst_so)], check=True)

    if readelf_bin.is_file():
        phdrs = subprocess.check_output(
            [str(readelf_bin), "-l", str(dst_so)], text=True
        )
        if "0x4000" not in phdrs:
            raise SystemExit(
                f"ERROR: {dst_so} is missing 16 KiB (0x4000) PT_LOAD alignment"
            )
        dynsyms = subprocess.check_output(
            [str(readelf_bin), "--dyn-syms", str(dst_so)], text=True
        )
        if "JNI_OnLoad" not in dynsyms:
            raise SystemExit(f"ERROR: {dst_so} does not export JNI_OnLoad")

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
