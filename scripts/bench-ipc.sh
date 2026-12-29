#!/usr/bin/env bash
# In-guest microbenchmarks over real QEMU U-mode traps and SDK RPCs.
# The timebase is QEMU virtual ticks (reported with the 10 MHz virt conversion);
# these are relative environment measurements, not target-board guarantees.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$repo/scripts/aista-env.sh"
out="${AISTA_BUILD_DIR:-$repo/target/qemu}"
qemu="${QEMU:-qemu-system-riscv64}"
runs="${BENCH_RUNS:-3}"
harts_list="${BENCH_HARTS:-1 2 4}"
timeout_s="${QEMU_TIMEOUT:-30}"
report="${BENCH_REPORT:-$repo/docs/evidence/perf/ipc-baseline.md}"
mkdir -p "$(dirname "$report")"
AISTA_BENCH_SUITE=1 bash "$repo/kernel/build-standalone.sh" >/dev/null
{
  echo "# QEMU U-mode syscall and RPC microbenchmark"
  echo
  echo "- date=$(date -Iseconds)"
  echo "- git=$(git -C "$repo" rev-parse HEAD)"
  echo "- qemu=$("$qemu" --version | head -1)"
  echo '- environment: QEMU virt, 128 MiB, RISC-V timebase 10 MHz (100 ns/tick)'
  echo '- clock: monotonic `SYS_RDTIME` virtual ticks, not host wall-clock or real hardware cycles'
  echo '- samples: empty syscall / immediate notification pair / uncontended yield: 4096 loops per run; call/reply: 256 per-call latency samples per run; parallel RPC: one and four independent client/server pairs, 128 calls per client, from a shared start barrier'
  echo "- repetitions: $runs per hart count; hart counts: $harts_list"
  echo '- `mticks_per_op` is milli-ticks/op (1000 ticks = 1 tick at this scale); `ns_per_op` converts ticks at 100 ns.'
  echo '- call/reply `same_hart`/`cross_hart` classify the server reply hart against the caller hart before each call; placement is scheduler-observed, not pinned; parallel `*_hart_mask` records every hart actually observed and `span_ticks` covers barrier release through all exits (one QEMU timebase, scheduler-dependent).'
  echo '- absolute values are QEMU-relative; no hardware performance claim is made.'
  for harts in $harts_list; do
    for i in $(seq 1 "$runs"); do
      log="$out/bench-ipc-smp${harts}-${i}.log"
      timeout "$timeout_s" "$qemu" -machine virt -bios default -m 128M -smp "$harts" \
        -display none -serial "file:$(aista_native_path "$log")" -monitor none -kernel "$(aista_native_path "$out/kernel/kernel.elf")"
      grep -Fq 'aista: bench-ipc-done' "$log" || { echo "FAIL: benchmark did not finish smp=$harts run=$i" >&2; exit 1; }
      grep -Fq 'init: all checks passed' "$log" || { echo "FAIL: regression checks failed smp=$harts run=$i" >&2; exit 1; }
      grep -Fq 'aista: bench-ipc-done' "$log"
      echo
      echo "## smp=$harts run=$i"
      echo '```text'
      grep -a -E '^BENCH(_PARALLEL)? ' "$log" | tr -d '\r'
      echo '```'
    done
  done
  echo
  echo "BENCH_IPC_OK harts=[$harts_list] runs=$runs"
} | tee "$report"
