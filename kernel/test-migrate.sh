#!/usr/bin/env bash
# Opt-in SMP evidence: each cooperative probe must run on at least two harts.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$repo/scripts/aista-env.sh"
out="${AISTA_BUILD_DIR:-$repo/target/qemu-migrate}"
qemu="${QEMU:-qemu-system-riscv64}"
timeout_s="${QEMU_TIMEOUT:-15}"
smp_list="${QEMU_SMP_LIST:-4}"
mkdir -p "$out"
AISTA_BUILD_DIR="$out" AISTA_MIGRATE_SUITE=1 bash "$repo/kernel/build-standalone.sh"
for harts in $smp_list; do
  log="$out/qemu-migrate-smp${harts}.log"
  set +e
  timeout "$timeout_s" "$qemu" -machine virt -bios default -m 128M -smp "$harts" \
    -display none -serial "file:$(aista_native_path "$log")" -monitor none -kernel "$(aista_native_path "$out/kernel/kernel.elf")"
  rc=$?
  set -e
  if [ "$rc" -ne 0 ]; then echo "FAIL: migrate suite QEMU -smp $harts rc=$rc" >&2; exit 1; fi
  for needle in \
    "init: opt-in cooperative tasks observed running on all four physical harts passed" \
    "init: opt-in forced IPI migration across harts 1->2->3 concurrent with PROTECT/UNMAP shootdown passed" \
    "init: all checks passed" \
    "AISTA_DONE "; do
    if ! grep -aqF "$needle" "$log"; then echo "FAIL: missing migration serial marker for -smp $harts: $needle" >&2; exit 1; fi
  done
  echo "OK: cooperative-migration -smp $harts"
done
echo "MIGRATE_SUITE_OK harts=[$smp_list]"
