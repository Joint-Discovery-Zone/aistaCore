#!/usr/bin/env bash
# Build and boot aistaCore under QEMU virt on several SMP configurations, then
# assert the observable single-core and multi-hart contract.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$repo/scripts/aista-env.sh"
out="${AISTA_BUILD_DIR:-$repo/target/qemu}"
qemu="${QEMU:-qemu-system-riscv64}"
timeout_s="${QEMU_TIMEOUT:-15}"
smp_list="${QEMU_SMP_LIST:-1 2 4}"

bash "$repo/kernel/build-standalone.sh"
mkdir -p "$out"

for harts in $smp_list; do
  if ! [[ "$harts" =~ ^[0-9]+$ ]] || [ "$harts" -lt 1 ] || [ "$harts" -gt 4 ]; then
    echo "FAIL: QEMU_SMP_LIST entries must be integers in 1..4 (MAX_HARTS=4): $harts" >&2
    exit 1
  fi
  log="$out/qemu-smoke-smp${harts}.log"
  log_native="$(aista_native_path "$log")"
  kernel_native="$(aista_native_path "$out/kernel/kernel.elf")"
  echo "=== QEMU virt -smp $harts ==="
  set +e
  timeout "$timeout_s" "$qemu" \
    -machine virt -bios default -m 128M -smp "$harts" \
    -display none -serial "file:$log_native" -monitor none \
    -kernel "$kernel_native"
  qemu_rc=$?
  set -e
  cat "$log"
  if [ "$qemu_rc" -ne 0 ]; then
    echo "FAIL: QEMU -smp $harts did not exit cleanly via SBI shutdown (rc=$qemu_rc)" >&2
    exit 1
  fi

  # Show only the kernel/user serial lines after the OpenSBI banner.
  serial="$(awk '/^aistaCore:/{show=1} show' "$log")"
  for needle in \
    "aistaCore: microkernel mechanisms only (SMP)" \
    "aista: harts online=$harts" \
    "init: user mode online" \
    "init: running on hart " \
    "init: capability rights enforced" \
    "init: invalid pointers rejected" \
    "init: echo replies verified" \
    "echo: shutdown received" \
    "init: capability revoke tree passed" \
    "init: W^X enforcement, immutable root authority and eager empty page-table reclaim passed" \
    "aista: mem-service-done" \
    "init: Untyped memory retype/split/revoke, U-mode Memory Service quota and zero-leak accounting passed" \
    "aista: ring-zero-copy-32k-ok" \
    "init: multi-frame 32 KiB lock-free zero-copy shared ring across independent AS passed" \
    "init: preemption pair passed" \
    "init: task hart affinity contract and pinned execution passed" \
    "aista: fault task=1 cause=13 stval=0x80200000" \
    "aista: fault task=2 cause=15 stval=0x40000000" \
    "init: fault isolation and zombie status passed" \
    "aista: exit task=1 code=42" \
    "init: child exit and wait passed" \
    "init: blocked task kill passed" \
    "init: running task kill passed" \
    "init: notifications passed" \
    "init: notification masks, poll and multiple masked waiters passed" \
    "init: call, one-shot reply, forged/replayed reply, server death and caller cancel, 3 rounds passed" \
    "init: capability transfer move, atomic receive failures, rollback and discard passed" \
    "init: shared frame zero-copy aliases, read-only downgrade, unmap/remap and lifetime passed" \
    "init: targeted stale-TLB downgrade, unmap, shared-alias and active AS/cap lifetime fault passed" \
    "init: independent address spaces share one frame with cross-hart stores observed by both tasks passed" \
    "init: task wait cycle rejected with ERR_BUSY and first waiter wakes with normal exit status passed" \
    "init: user frame donation rejects alias and live-PTE pins, transfers sole ownership and feeds reusable bank passed" \
    "init: cross-task revoke passed" \
    "init: memory, frames and task lifecycle reclaim passed" \
    "init: irq delegation bookkeeping passed" \
    "init: 5000 invalid syscall argument combinations plus valid-handle bad copies rejected passed" \
    "init: capability-slot exhaustion rollback and reuse passed" \
    "init: protected MMIO rights, collision rollback and real U-mode UART transmit passed" \
    "aista: user-mmio-uart-ok" \
    "aista: user-irq-uart-ok" \
    "aista: user-irq-uart-restarted" \
    "init: PLIC UART interrupt drives user output, blocked-driver death unbinds, restart reuses source passed" \
    "init: capability-gated DMA address query enforces RIGHT_DMA and RW frame rights passed" \
    "aista: user-elf64-loaded-ok" \
    "init: pure U-mode ELF64 loader with W^X segments, .data and zeroed .bss passed" \
    "aista: uart-service-rpc-ok" \
    "aista: registry-service-done" \
    "init: Service Registry discovery and persistent U-mode UART driver service RPC passed" \
    "aista: kv-sdk-client-ok" \
    "kv_client: in-flight result=no-entry" \
    "aista: kv-sdk-client-recovered" \
    "init: U-mode KV service, typed SDK client, in-flight death and capability recovery passed" \
    "echo: first reply sent on hart " \
    "init: all checks passed" \
    "aista: exit task=0 code=0" \
    "AISTA_DONE exited=643 faulted=5 killed=9 bad=4 harts_used="
  do
    if ! grep -Fq -- "$needle" <<<"$serial"; then
      echo "FAIL: missing serial expectation for -smp $harts: $needle" >&2
      exit 1
    fi
  done
  for forbidden in "init: FAILED" "probe: survived" "KERNEL PANIC" "AISTA_DEADLOCK" \
    "echo: receive failed" "echo: send failed" "S-mode exception" "trap without current task"
  do
    if grep -Fq -- "$forbidden" <<<"$serial"; then
      echo "FAIL: unexpected serial output for -smp $harts: $forbidden" >&2
      exit 1
    fi
  done

  done_line="$(grep -E '^AISTA_DONE ' <<<"$serial" | tail -n 1 | tr -d '\r')"
  prefix="AISTA_DONE exited=643 faulted=5 killed=9 bad=4 harts_used="
  case "$done_line" in
    "$prefix"*" status=2") used="${done_line#"$prefix"}" ;;
    *) echo "FAIL: unexpected final line for -smp $harts: $done_line" >&2; exit 1 ;;
  esac
  used="${used% status=2}"
  if ! [[ "$used" =~ ^[0-9]+$ ]] || [ "$used" -lt 1 ] || [ "$used" -gt "$harts" ]; then
    echo "FAIL: harts_used=$used is out of range for -smp $harts" >&2
    exit 1
  fi
  # On SMP boots at least one secondary hart must actually run a U-mode task;
  # a run where only the boot hart ever executes user code is a regression.
  if [ "$harts" -ge 2 ] && [ "$used" -lt 2 ]; then
    echo "FAIL: -smp $harts booted but only $used hart(s) executed user tasks" >&2
    exit 1
  fi
  echo "OK: -smp $harts online=$harts harts_used=$used"
  cp "$log" "$out/qemu-smoke.log"
done
echo "QEMU_SMOKE_OK harts=[$smp_list]"
