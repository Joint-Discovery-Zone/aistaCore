#!/usr/bin/env bash
# Build a test-only kernel with one deterministic RECV_REPLY copy fault and
# verify that the queued call survives a retry on each SMP configuration.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$repo/scripts/aista-env.sh"
out="${AISTA_BUILD_DIR:-$repo/target/qemu-fault}"
qemu="${QEMU:-qemu-system-riscv64}"
timeout_s="${QEMU_TIMEOUT:-15}"
smp_list="${QEMU_SMP_LIST:-1 2 4}"
mkdir -p "$out"
AISTA_BUILD_DIR="$out" AISTA_FAULT_SUITE=1 bash "$repo/kernel/build-standalone.sh"
for harts in $smp_list; do
  log="$out/qemu-fault-smp${harts}.log"
  set +e
  timeout "$timeout_s" "$qemu" -machine virt -bios default -m 128M -smp "$harts" \
    -display none -serial "file:$(aista_native_path "$log")" -monitor none -kernel "$(aista_native_path "$out/kernel/kernel.elf")"
  rc=$?
  set -e
  if [ "$rc" -ne 0 ]; then echo "FAIL: fault suite QEMU -smp $harts rc=$rc" >&2; exit 1; fi
  for needle in \
    "init: opt-in RECV_REPLY copy fault returns ERR_FAULT, retains queued call and retries once passed" \
    "init: opt-in 6-site deterministic fault injection matrix rollback and zero-leak verified passed" \
    "init: all checks passed" \
    "AISTA_DONE exited=645 faulted=5 killed=9 bad=4 harts_used=$harts "; do
    if ! grep -aqF "$needle" "$log"; then echo "FAIL: missing fault-suite serial marker for -smp $harts: $needle" >&2; exit 1; fi
  done
  echo "OK: injected-fault -smp $harts"
done
echo "FAULT_SUITE_OK harts=[$smp_list]"
