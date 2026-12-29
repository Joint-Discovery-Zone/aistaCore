#!/usr/bin/env bash
# Unified one-click entry. Exit code is non-zero on any failed expectation.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$repo/scripts/aista-env.sh"
py="${PYTHON:-python3}"
mode="${1:-smoke}"
smoke() { bash "$repo/kernel/test-qemu.sh"; }
stress() {
  if [ -x "$repo/kernel/test-stress.sh" ] || [ -f "$repo/kernel/test-stress.sh" ]; then
    bash "$repo/kernel/test-stress.sh"
  else
    local runs="${AISTA_STRESS_RUNS:-3}" i
    for i in $(seq 1 "$runs"); do
      echo "=== baseline stress $i/$runs (-smp 4) ==="
      QEMU_SMP_LIST=4 bash "$repo/kernel/test-qemu.sh" >/tmp/aista-stress-$i.log
      grep -E '^OK: -smp|QEMU_SMOKE_OK' /tmp/aista-stress-$i.log
    done
  fi
}
# 所有模式先检查 ABI 源码、文档调用表与分派符号是否同步。
"$py" "$(aista_native_path "$repo/scripts/check-abi.py")"
case "$mode" in
  smoke) smoke ;;
  stress) stress ;;
  bench) bash "$repo/scripts/bench-boot.sh" ;;
  bench-ipc) bash "$repo/scripts/bench-ipc.sh" ;;
  all) smoke; stress; bash "$repo/scripts/bench-boot.sh" ;;
  *) echo "usage: $0 {smoke|stress|bench|bench-ipc|all}" >&2; exit 2 ;;
esac
