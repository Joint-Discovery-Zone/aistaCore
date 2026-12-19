#!/usr/bin/env bash
# SMP stress: every boot runs four harts through synchronous TLB shootdown,
# 600-round frame/task recycling, blocked-task kills and the 5000-case invalid
# syscall matrix. Any lost wakeup, stuck shootdown ACK or corrupted metadata
# fails the boot or times out.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
runs="${AISTA_STRESS_RUNS:-8}"
if ! [[ "$runs" =~ ^[1-9][0-9]*$ ]]; then
  echo "FAIL: AISTA_STRESS_RUNS must be a positive integer" >&2
  exit 2
fi
for i in $(seq 1 "$runs"); do
  log="/tmp/aista-stress-$i.log"
  echo "=== G1 SMP stress $i/$runs (-smp 4) ==="
  if ! QEMU_SMP_LIST=4 QEMU_TIMEOUT="${QEMU_TIMEOUT:-20}"   bash "$repo/kernel/test-qemu.sh" >"$log" 2>&1; then
    cat "$log" >&2
    echo "FAIL: SMP stress iteration $i" >&2
    exit 1
  fi
  grep -aE '^OK: -smp 4|QEMU_SMOKE_OK|harts_used=' "$log" | tail -n 2
done
echo "AISTA_STRESS_OK runs=$runs harts=4"
