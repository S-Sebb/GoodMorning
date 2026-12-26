#!/usr/bin/env bash
# Reproducible cross-compilation script for `gm_android` (`libgoodmorning_android.so`).
#
# Usage:
#   ./android/build-rust.sh [--profile android-release|release|dev] [--abi arm64-v8a[,x86_64]]
#
# Builds 16 KiB page-aligned Android shared libraries (`-C link-arg=-Wl,-z,max-page-size=16384`),
# copies them into `android/app/src/main/jniLibs/<abi>/libgoodmorning_android.so`, and verifies
# ELF PT_LOAD alignment (`0x4000`) and exported `JNI_OnLoad`.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
MANIFEST="$REPO_ROOT/rust/Cargo.toml"
JNILIBS_DIR="$SCRIPT_DIR/app/src/main/jniLibs"

PROFILE="android-release"
ABIS="arm64-v8a"
API_LEVEL="${ANDROID_API_LEVEL:-26}"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --profile)
            PROFILE="$2"
            shift 2
            ;;
        --abi)
            ABIS="$2"
            shift 2
            ;;
        --api)
            API_LEVEL="$2"
            shift 2
            ;;
        *)
            echo "Unknown argument: $1" >&2
            exit 2
            ;;
    esac
done

resolve_ndk() {
    if [[ -n "${ANDROID_NDK_HOME:-}" && -d "$ANDROID_NDK_HOME" ]]; then
        echo "$ANDROID_NDK_HOME"
        return 0
    fi
    if [[ -n "${ANDROID_NDK_ROOT:-}" && -d "$ANDROID_NDK_ROOT" ]]; then
        echo "$ANDROID_NDK_ROOT"
        return 0
    fi
    local sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
    if [[ -n "$sdk" && -d "$sdk/ndk" ]]; then
        local latest
        latest="$(ls -1d "$sdk/ndk"/* 2>/dev/null | sort -V | tail -n 1 || true)"
        if [[ -n "$latest" && -d "$latest" ]]; then
            echo "$latest"
            return 0
        fi
    fi
    echo "Android NDK not found; set ANDROID_NDK_HOME or ANDROID_HOME." >&2
    exit 1
}

NDK_DIR="$(resolve_ndk)"
HOST_TAG="linux-x86_64"
if [[ -d "$NDK_DIR/toolchains/llvm/prebuilt/darwin-arm64" ]]; then
    HOST_TAG="darwin-arm64"
elif [[ -d "$NDK_DIR/toolchains/llvm/prebuilt/darwin-x86_64" ]]; then
    HOST_TAG="darwin-x86_64"
fi

LLVM_BIN="$NDK_DIR/toolchains/llvm/prebuilt/$HOST_TAG/bin"
AR_BIN="$LLVM_BIN/llvm-ar"
READELF_BIN="$LLVM_BIN/llvm-readelf"
STRIP_BIN="$LLVM_BIN/llvm-strip"

TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/rust/target}"
PROFILE_OUT_DIR="$PROFILE"
if [[ "$PROFILE" == "dev" ]]; then
    PROFILE_OUT_DIR="debug"
fi

IFS=',' read -r -a ABI_LIST <<< "$ABIS"
for abi in "${ABI_LIST[@]}"; do
    case "$abi" in
        arm64-v8a)
            TRIPLE="aarch64-linux-android"
            TRIPLE_UPPER="AARCH64_LINUX_ANDROID"
            TRIPLE_UNDERSCORE="aarch64_linux_android"
            CLANG_PREFIX="aarch64-linux-android${API_LEVEL}"
            ;;
        x86_64)
            TRIPLE="x86_64-linux-android"
            TRIPLE_UPPER="X86_64_LINUX_ANDROID"
            TRIPLE_UNDERSCORE="x86_64_linux_android"
            CLANG_PREFIX="x86_64-linux-android${API_LEVEL}"
            ;;
        *)
            echo "Unsupported ABI: $abi (expected arm64-v8a or x86_64)" >&2
            exit 2
            ;;
    esac

    LINKER="$LLVM_BIN/${CLANG_PREFIX}-clang"
    CXX="$LLVM_BIN/${CLANG_PREFIX}-clang++"
    if [[ ! -x "$LINKER" ]]; then
        echo "NDK clang linker missing at $LINKER" >&2
        exit 1
    fi

    echo "==> Building gm_android ($abi / $TRIPLE, profile=$PROFILE)"
    env \
        "CARGO_TARGET_${TRIPLE_UPPER}_LINKER=$LINKER" \
        "CARGO_TARGET_${TRIPLE_UPPER}_RUSTFLAGS=-C link-arg=-Wl,-z,max-page-size=16384" \
        "CC_${TRIPLE_UNDERSCORE}=$LINKER" \
        "CXX_${TRIPLE_UNDERSCORE}=$CXX" \
        "AR_${TRIPLE_UNDERSCORE}=$AR_BIN" \
        cargo build \
            --manifest-path "$MANIFEST" \
            -p gm_android \
            --target "$TRIPLE" \
            --profile "$PROFILE" \
            --target-dir "$TARGET_DIR"

    RAW_SO="$TARGET_DIR/$TRIPLE/$PROFILE_OUT_DIR/libgoodmorning_android.so"
    if [[ ! -f "$RAW_SO" ]]; then
        echo "Expected compiled shared library at $RAW_SO" >&2
        exit 1
    fi

    DST_DIR="$JNILIBS_DIR/$abi"
    mkdir -p "$DST_DIR"
    DST_SO="$DST_DIR/libgoodmorning_android.so"
    cp "$RAW_SO" "$DST_SO"

    if [[ -x "$STRIP_BIN" && "$PROFILE" == "dev" ]]; then
        "$STRIP_BIN" --strip-debug "$DST_SO"
    fi

    if [[ -x "$READELF_BIN" ]]; then
        PHDRS="$("$READELF_BIN" -l "$DST_SO")"
        if ! grep -q "0x4000" <<< "$PHDRS"; then
            echo "ERROR: $DST_SO is missing 16 KiB (0x4000) PT_LOAD alignment" >&2
            exit 1
        fi
        DYNSYMS="$("$READELF_BIN" --dyn-syms "$DST_SO")"
        if ! grep -q "JNI_OnLoad" <<< "$DYNSYMS"; then
            echo "ERROR: $DST_SO does not export JNI_OnLoad" >&2
            exit 1
        fi
    fi

    echo "    Staged $DST_SO ($(du -h "$DST_SO" | cut -f1))"
done
