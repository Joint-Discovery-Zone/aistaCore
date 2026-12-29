#!/usr/bin/env bash
# Build and run the external-input UART RX test on selected hart counts.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$repo/scripts/aista-env.sh"
out="${AISTA_BUILD_DIR:-$repo/target/qemu}"
timeout_s="${QEMU_TIMEOUT:-20}"
smp_list="${QEMU_SMP_LIST:-1 2 4}"
AISTA_UART_RX_SUITE=1 bash "$repo/kernel/build-standalone.sh"
for harts in $smp_list; do
  log="$out/qemu-uart-rx-smp${harts}.log"
  "${PYTHON:-python3}" "$(aista_native_path "$repo/kernel/test-uart-rx.py")" --kernel "$(aista_native_path "$out/kernel/kernel.elf")" \
    --smp "$harts" --log "$(aista_native_path "$log")" --timeout "$timeout_s"
done
echo "UART_RX_SUITE_OK harts=[$smp_list]"
