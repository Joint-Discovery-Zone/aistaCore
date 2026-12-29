#!/usr/bin/env bash
set -euo pipefail
# Build aistaCore and its three U-mode images from source. No libstd or libc
# is linked into any image; only core/compiler_builtins from the included
# rustc target sysroot are available.
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$repo/scripts/aista-env.sh"
out="${AISTA_BUILD_DIR:-$repo/target/qemu}"
out_native="$(aista_native_path "$out")"
repo_native="$(aista_native_path "$repo")"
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
  --emit=dep-info="$out_native/abi.d",link -o "$out_native/libaista_abi.rlib" "$repo_native/kernel/abi.rs"

# Test payloads are built before init because init embeds their raw images.
kernel_suite=()
for service in echo probe child waiter spinner notify_mask replier caller cap_receiver shared_frame tlb_toucher frame_sharer wait_cycler uart_driver uart_irq_driver uart_rx_driver audit_service kv_service kv_client blob_service blob_client mem_service ring_service ring_client registry_service uart_service service_client virtio_blk_driver elf_demo affinity_probe fuzz_worker bench_ipc bench_parallel migrator chaos cap_churn sched_worker init; do
  init_suite=()
  if [ "$service" = init ] && [ "${AISTA_UART_RX_SUITE:-0}" = 1 ]; then
    init_suite+=(--cfg aista_uart_rx_suite)
  fi
  if [ "$service" = init ] && [ "${AISTA_BENCH_SUITE:-0}" = 1 ]; then
    init_suite+=(--cfg aista_bench_suite)
  fi
  if [ "$service" = init ] && [ "${AISTA_FAULT_SUITE:-0}" = 1 ]; then
    init_suite+=(--cfg aista_fault_suite)
    kernel_suite+=(--cfg aista_fault_suite)
  fi
  if [ "$service" = init ] && [ "${AISTA_MIGRATE_SUITE:-0}" = 1 ]; then
    init_suite+=(--cfg aista_migrate_suite)
  fi
  if [ "$service" = init ] && [ "${AISTA_RANDOM_SUITE:-0}" = 1 ]; then
    init_suite+=(--cfg aista_random_suite)
  fi
  if [ "$service" = init ] && [ "${AISTA_VIRTIO_SUITE:-0}" = 1 ]; then
    init_suite+=(--cfg aista_virtio_suite)
  fi
  linker_script="$repo_native/kernel/user.ld"
  if [ "$service" = elf_demo ]; then
    linker_script="$repo_native/kernel/user-elf.ld"
  fi
  AISTA_OUT="$out_native" "$rustc" --crate-name "aista_$service" --crate-type bin \
    "${common[@]}" "${init_suite[@]}" -C linker="$ld" -C link-arg=-T -C link-arg="$linker_script" \
    -C link-arg=--gc-sections -C link-arg=--no-relax \
    --extern aista_abi="$out_native/libaista_abi.rlib" \
    --emit=dep-info="$out_native/user/$service.d",link -o "$out_native/user/$service.elf" \
    "$repo_native/kernel/users/$service.rs"
  if [ "$service" = elf_demo ]; then
    cp "$out_native/user/$service.elf" "$out_native/$service.elf"
  else
    "$objcopy" -O binary "$out_native/user/$service.elf" "$out_native/$service.bin"
  fi
done

AISTA_OUT="$out_native" "$rustc" --crate-name aista_kernel --crate-type bin \
  "${common[@]}" "${kernel_suite[@]}" -C linker="$ld" -C link-arg=-T -C link-arg="$repo_native/kernel/link.ld" \
  -C link-arg=--gc-sections -C link-arg=--no-relax \
  --extern aista_abi="$out_native/libaista_abi.rlib" --emit=dep-info="$out_native/kernel.d",link -o "$out_native/kernel/kernel.elf" "$repo_native/kernel/main.rs"
echo "built: $out/kernel/kernel.elf and init/echo/probe/child/waiter/spinner images"
