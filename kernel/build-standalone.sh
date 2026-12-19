#!/usr/bin/env bash
set -euo pipefail
# Build aistaCore, the minimal initial U-mode image and the acceptance test
# payloads from source. No libstd or libc is linked into any image; only
# core/compiler_builtins from the included rustc target sysroot are available.
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out="${AISTA_BUILD_DIR:-$repo/target/qemu}"
target=riscv64gc-unknown-none-elf
rustc="${RUSTC:-rustc}"
rustc_bin="$rustc"
if [ "$rustc_bin" = rustc ]; then rustc_bin="$(command -v rustc)"; fi
rustc_version="$("$rustc_bin" --version 2>/dev/null || true)"
# Prefer an explicit sysroot, then the local verified 1.85.1 sysroot when the
# compiler matches its metadata, then the active rustc sysroot.
if [ -n "${AISTA_NONE_SYSROOT:-}" ]; then
  sysroot="$AISTA_NONE_SYSROOT"
elif [[ "$rustc_version" == "rustc 1.85.1 "* ]] && [ -d "$repo/vendor/rust-std-1.85.1/lib/rustlib/$target/lib" ]; then
  sysroot="$repo/vendor/rust-std-1.85.1"
else
  sysroot="$("$rustc_bin" --print sysroot)"
fi
if [ ! -d "$sysroot/lib/rustlib/$target/lib" ]; then
  echo "error: no $target core library under $sysroot; install it (rustup target add $target) or set AISTA_NONE_SYSROOT" >&2
  exit 1
fi
ld="${LD_LLD:-ld.lld}"
objcopy="${OBJCOPY:-riscv64-linux-gnu-objcopy}"
mkdir -p "$out/user" "$out/kernel"
common=(--edition=2021 --target "$target" --sysroot "$sysroot"
  -C panic=abort -C opt-level=s -C debug-assertions=off -C overflow-checks=on
  -C relocation-model=static -C link-arg=-melf64lriscv)

"$rustc" --crate-name aista_abi --crate-type rlib "${common[@]}" \
  --emit=dep-info="$out/abi.d",link -o "$out/libaista_abi.rlib" "$repo/kernel/abi.rs"

# Test payloads are built before init because init embeds their raw images.
for service in echo probe child waiter spinner init; do
  case "$service" in
    init) src="$repo/kernel/users/init.rs" ;;
    *) src="$repo/kernel/tests/users/$service.rs" ;;
  esac
  AISTA_OUT="$out" "$rustc" --crate-name "aista_$service" --crate-type bin \
    "${common[@]}" -C linker="$ld" -C link-arg=-T -C link-arg="$repo/kernel/user.ld" \
    -C link-arg=--gc-sections -C link-arg=--no-relax \
    --extern aista_abi="$out/libaista_abi.rlib" \
    --emit=dep-info="$out/user/$service.d",link -o "$out/user/$service.elf" \
    "$src"
  "$objcopy" -O binary "$out/user/$service.elf" "$out/$service.bin"
done

AISTA_OUT="$out" "$rustc" --crate-name aista_kernel --crate-type bin \
  "${common[@]}" -C linker="$ld" -C link-arg=-T -C link-arg="$repo/kernel/link.ld" \
  -C link-arg=--gc-sections -C link-arg=--no-relax \
  --extern aista_abi="$out/libaista_abi.rlib" --emit=dep-info="$out/kernel.d",link -o "$out/kernel/kernel.elf" "$repo/kernel/main.rs"
echo "built: $out/kernel/kernel.elf and init/echo/probe/child/waiter/spinner images"
