#!/usr/bin/env bash
# Opt-in G4 second-device suite: real U-mode VirtIO-MMIO v2 block driver with
# capability-gated DMA + delegated PLIC IRQ doing sector write & readback.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$repo/scripts/aista-env.sh"
out="${AISTA_BUILD_DIR:-$repo/target/qemu-virtio}"
qemu="${QEMU:-qemu-system-riscv64}"
timeout_s="${QEMU_TIMEOUT:-20}"
smp_list="${QEMU_SMP_LIST:-1 2 4}"
mkdir -p "$out"
AISTA_BUILD_DIR="$out" AISTA_VIRTIO_SUITE=1 bash "$repo/kernel/build-standalone.sh"
disk="$out/virtio-test-disk.img"
dd if=/dev/zero of="$disk" bs=4096 count=16 >/dev/null 2>&1
disk_native="$(aista_native_path "$disk")"
kernel_native="$(aista_native_path "$out/kernel/kernel.elf")"

for harts in $smp_list; do
  log="$out/qemu-virtio-smp${harts}.log"
  log_native="$(aista_native_path "$log")"
  # Reset disk before each SMP boot so sector 0 starts all zeroes.
  dd if=/dev/zero of="$disk" bs=4096 count=16 >/dev/null 2>&1
  set +e
  timeout "$timeout_s" "$qemu" -machine virt -bios default -m 128M -smp "$harts" \
    -global virtio-mmio.force-legacy=false \
    -drive "if=none,file=$disk_native,format=raw,id=hd0" \
    -device virtio-blk-device,drive=hd0 \
    -display none -serial "file:$log_native" -monitor none \
    -kernel "$kernel_native"
  rc=$?
  set -e
  if [ "$rc" -ne 0 ]; then
    cat "$log" >&2 || true
    echo "FAIL: virtio suite QEMU -smp $harts rc=$rc" >&2
    exit 1
  fi
  for needle in \
    "aista: user-virtio-blk-dma-ok" \
    "init: opt-in U-mode VirtIO-MMIO v2 block driver DMA write/readback and PLIC IRQ passed" \
    "init: all checks passed" \
    "AISTA_DONE "; do
    if ! grep -aqF "$needle" "$log"; then
      cat "$log" >&2 || true
      echo "FAIL: missing virtio-suite serial marker for -smp $harts: $needle" >&2
      exit 1
    fi
  done
  echo "OK: virtio-blk-dma -smp $harts"
done
echo "VIRTIO_SUITE_OK harts=[$smp_list]"
