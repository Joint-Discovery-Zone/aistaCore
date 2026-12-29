#!/usr/bin/env bash
# Opt-in deterministic pseudo-random syscall/argument storm on SMP.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$repo/scripts/aista-env.sh"
out="${AISTA_BUILD_DIR:-$repo/target/qemu-random}"
qemu="${QEMU:-qemu-system-riscv64}"
timeout_s="${QEMU_TIMEOUT:-15}"
smp_list="${QEMU_SMP_LIST:-4 4}"
mkdir -p "$out"
AISTA_BUILD_DIR="$out" AISTA_RANDOM_SUITE=1 bash "$repo/kernel/build-standalone.sh"
for harts in $smp_list; do
  log="$out/qemu-random-smp${harts}.log"
  set +e
  timeout "$timeout_s" "$qemu" -machine virt -bios default -m 128M -smp "$harts" \
    -display none -serial "file:$(aista_native_path "$log")" -monitor none -kernel "$(aista_native_path "$out/kernel/kernel.elf")"
  rc=$?
  set -e
  if [ "$rc" -ne 0 ]; then echo "FAIL: random suite QEMU -smp $harts rc=$rc" >&2; exit 1; fi
  for needle in \
    "init: opt-in deterministic pseudo-random syscall storm completed without blocking or panic passed" \
    "init: opt-in two tasks churned 1024 create/delete/reuse cycles each rejecting stale tagged and legacy handles passed" \
    "init: opt-in 4-hart concurrent legal-mutation SMP fuzz completed with zero resource leaks passed" \
    "init: all checks passed" \
    "AISTA_DONE "; do
    if ! grep -aqF "$needle" "$log"; then echo "FAIL: missing random-suite serial marker for -smp $harts: $needle" >&2; exit 1; fi
  done
  echo "OK: deterministic-random -smp $harts"
done
echo "RANDOM_SUITE_OK harts=[$smp_list]"
