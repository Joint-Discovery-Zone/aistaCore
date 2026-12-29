#!/usr/bin/env bash
# Host wall-clock QEMU board boot-to-SBI-shutdown baseline for the current image.
# This is an E2/QEMU relative measurement, not target-hardware absolute cycles.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$repo/scripts/aista-env.sh"
runs="${BENCH_RUNS:-7}"
out="${AISTA_BUILD_DIR:-$repo/target/qemu}"
qemu="${QEMU:-qemu-system-riscv64}"
logdir="$repo/docs/evidence/perf"
mkdir -p "$logdir"
bash "$repo/kernel/build-standalone.sh" >/dev/null
results=()
for i in $(seq 1 "$runs"); do
  log="$out/bench-boot-$i.log"
  start=$(date +%s%N)
  timeout 20 "$qemu" -machine virt -bios default -m 128M -smp 1 \
    -display none -serial "file:$(aista_native_path "$log")" -monitor none \
    -kernel "$(aista_native_path "$out/kernel/kernel.elf")"
  end=$(date +%s%N)
  grep -Fq 'exit task=0 code=0' "$log" || { echo "FAIL: boot run $i did not pass init" >&2; exit 1; }
  grep -Fq 'AISTA_DONE' "$log" || { echo "FAIL: boot run $i missing AISTA_DONE" >&2; exit 1; }
  results+=($(( (end - start) / 1000000 )))
done
printf '%s\n' "${results[@]}" | sort -n > "$out/bench-boot-sorted.txt"
mapfile -t sorted < "$out/bench-boot-sorted.txt"
sum=0; for ms in "${sorted[@]}"; do sum=$((sum+ms)); done
mean=$(( sum / runs ))
median="${sorted[$((runs/2))]}"
min="${sorted[0]}"; max="${sorted[$((runs-1))]}"
{
  echo "# QEMU boot-to-shutdown host wall-clock baseline"
  echo "date=$(date -Iseconds)"
  echo "git=$(git -C "$repo" rev-parse HEAD)"
  echo "qemu=$("$qemu" --version | head -1)"
  echo "runtime=rustc $("${RUSTC:-rustc}" --version 2>&1)"
  echo "machine=virt,bios=default,m=128M,smp=1,display=none,serial=file,monitor=none"
  echo "metric=host wall-clock ms for qemu process (build to SBI shutdown), includes init test work"
  echo "runs=$runs samples_ms=${results[*]}"
  echo "min=$min median=$median mean=$mean max=$max"
} | tee "$logdir/boot-baseline.md"

