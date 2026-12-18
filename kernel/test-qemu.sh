#!/usr/bin/env bash
# Build and boot aistaCore under QEMU virt, then assert the observable contract.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out="${AISTA_BUILD_DIR:-$repo/target/qemu}"
qemu="${QEMU:-qemu-system-riscv64}"
log="${AISTA_QEMU_LOG:-$out/qemu-smoke.log}"
timeout_s="${QEMU_TIMEOUT:-15}"

"$repo/kernel/build-standalone.sh"
mkdir -p "$out"
set +e
timeout "$timeout_s" "$qemu" \
  -machine virt -bios default -m 128M -smp 1 \
  -display none -serial "file:$log" -monitor none \
  -kernel "$out/kernel/kernel.elf"
qemu_rc=$?
set -e
cat "$log"
if [ "$qemu_rc" -ne 0 ]; then
  echo "FAIL: QEMU did not exit cleanly via SBI shutdown (rc=$qemu_rc)" >&2
  exit 1
fi

# Show only the kernel/user serial lines after the OpenSBI banner.
serial="$(awk '/^aistaCore:/{show=1} show' "$log")"
for needle in \
  "aistaCore: QEMU RV64 microkernel" \
  "init: user mode online" \
  "init: capability rights enforced" \
  "init: invalid pointers rejected" \
  "aista: fault task=1 cause=13 stval=0x80200000" \
  "aista: fault task=2 cause=15 stval=0x40000000" \
  "echo: first reply sent" \
  "init: echo reply 0 verified" \
  "init: echo reply 1 verified" \
  "init: echo reply 2 verified" \
  "init: echo replies verified" \
  "init: all checks passed" \
  "aista: exit task=0 code=0" \
  "echo: shutdown received" \
  "aista: exit task=3 code=0" \
  "AISTA_DONE exited=2 faulted=2 status=0"
do
  if ! grep -Fq -- "$needle" <<<"$serial"; then
    echo "FAIL: missing serial expectation: $needle" >&2
    exit 1
  fi
done
for forbidden in "init: FAILED" "probe: survived" "KERNEL PANIC" "echo: receive failed" "echo: send failed"; do
  if grep -Fq -- "$forbidden" <<<"$serial"; then
    echo "FAIL: unexpected serial output: $forbidden" >&2
    exit 1
  fi
done
echo "QEMU_SMOKE_OK $log"
