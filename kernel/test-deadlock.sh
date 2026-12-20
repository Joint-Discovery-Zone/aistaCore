#!/usr/bin/env bash
# Opt-in deadlock report check: a system whose only task is parked in SYS_CALL
# with no server must be reaped as AISTA_DEADLOCK, never reported as a clean
# AISTA_DONE shutdown.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$repo/scripts/aista-env.sh"
out="${AISTA_BUILD_DIR:-$repo/target/qemu-deadlock}"
timeout_s="${QEMU_TIMEOUT:-15}"
qemu="${QEMU:-qemu-system-riscv64}"
smp_list="${QEMU_SMP_LIST:-1 2 4}"
mkdir -p "$out"
AISTA_BUILD_DIR="$out" AISTA_DEADLOCK_SUITE=1 bash "$repo/kernel/build-standalone.sh"
for harts in $smp_list; do
  log="$out/qemu-deadlock-smp${harts}.log"
  set +e
  timeout "$timeout_s" "$qemu" -machine virt -bios default -m 128M -smp "$harts" \
    -display none -serial "file:$log" -monitor none -kernel "$out/kernel/kernel.elf"
  rc=$?
  set -e
  if [ "$rc" -ne 0 ]; then echo "FAIL: deadlock suite QEMU -smp $harts rc=$rc" >&2; exit 1; fi
  if ! grep -aqF "AISTA_DEADLOCK blocked=1 status=1" "$log"; then
    echo "FAIL: deadlock suite did not report AISTA_DEADLOCK for -smp $harts" >&2
    exit 1
  fi
  if grep -aqF "AISTA_DONE" "$log"; then
    echo "FAIL: deadlock suite reported AISTA_DONE for -smp $harts" >&2
    exit 1
  fi
  echo "OK: deadlock-report -smp $harts"
done
echo "DEADLOCK_SUITE_OK harts=[$smp_list]"
