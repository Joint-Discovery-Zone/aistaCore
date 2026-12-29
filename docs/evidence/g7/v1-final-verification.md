# aistaCore v1.0.0 (QEMU) Final Verification Evidence

- Date: `2026-12-29` (Asia/Shanghai)
- Branch: `feat/complete-v1-kernel` (code baseline `7522a4a` + zero-warning cleanups & ABI/docs sync)
- Toolchain: `rustc 1.85.1 (4eb161250 2025-03-15)` + `riscv64gc-unknown-none-elf` + `rust-lld` + `llvm-objcopy`
- Emulator: `xPack QEMU emulator version 9.2.4` (`virt`, `-m 128M`, OpenSBI v1.5.1, 10 MHz timebase)
- Compiler Warnings: **0 warnings** across all kernel & U-mode builds (`smoke`, `stress`, `boot`, `fault`, `migrate`, `random`, `uart-rx`, `virtio`, `bench-ipc`, `cargo test`)

## 1. Full Verification Matrix (All Passed, Exit Code 0)

| # | Command | Coverage | Result |
|---:|---|---|---|
| 1 | `python scripts/check-abi.py` | Single-source ABI check (`kernel/abi.rs` vs `MICROKERNEL.md`, `ABI_MATRIX.md`, `kernel/objects/*.rs` + `main.rs`) | `ABI_CHECK_OK version=0x0001_0000 syscalls=49 numbers=1..50 dispatch=49 errors=9 rights=22` |
| 2 | `bash scripts/regression.sh all` (`smoke`) | Clean build + QEMU `-smp 1/2/4` full contract (Sv39/W^X/PT reclaim, Untyped, MemService, 32 KiB Ring, ELF64 loader, Registry, persistent UART service, KV+Audit recovery, SchedPolicy, Affinity, AccountingInfo) | `QEMU_SMOKE_OK harts=[1 2 4]` (`exited=643 faulted=5 killed=9 bad=4`), 0 warnings |
| 3 | `bash scripts/regression.sh all` (`stress`) | 8 independent `-smp 4` runs of full smoke + 600-round lifecycle/shootdown stress | `AISTA_STRESS_OK runs=8 harts=4` (8/8 passed) |
| 4 | `bash scripts/regression.sh all` (`bench`) | 7 runs `-smp 1` boot-to-shutdown wall-clock (`docs/evidence/perf/boot-baseline.md`) | `min=1476 median=1559 mean=1565 max=1655` ms (includes full 643-task v1.0.0 init suite) |
| 5 | `QEMU_SMP_LIST="1 2 4" bash kernel/test-fault.sh` | 6-site deterministic opt-in fault injection (`RECV_REPLY`, `RECV_CAPS`, `REPLY`, `NOTIFY_WAIT_MASK`, `MAP` L0 PT OOM, `CALL`) + zero-leak `AccountingInfo` check | `FAULT_SUITE_OK harts=[1 2 4]`, 0 warnings |
| 6 | `QEMU_SMP_LIST="4 4" bash kernel/test-migrate.sh` | Forced IPI affinity migration across harts 1→2→3 concurrent with `PROTECT`/`UNMAP` TLB shootdown + cooperative 4-hart migration | `MIGRATE_SUITE_OK harts=[4 4]`, 0 warnings |
| 7 | `QEMU_SMP_LIST="1 2 4" bash kernel/test-random.sh` | 4-hart legal-mutation SMP fuzzer (4×256 rounds Untyped/Frame/Map/Protect/Unmap/Derive/Revoke/IPC/Notify + zero-leak check) + 4×4096 chaos storm + 2×1024 tagged cap churn/transfer | `RANDOM_SUITE_OK harts=[1 2 4]`, 0 warnings |
| 8 | `QEMU_SMP_LIST="1 2 4" bash kernel/test-uart-rx.sh` | External 16550 UART RX via serial socket, PLIC IRQ10 wakeup & WFI idle wakeup | `UART_RX_SUITE_OK harts=[1 2 4]`, 0 warnings |
| 9 | `QEMU_SMP_LIST="1 2 4" bash kernel/test-virtio.sh` | Pure U-mode VirtIO-BLK v2 DMA driver (`SYS_FRAME_DMA_ADDR=50`), 512B sector write + DMA readback + delegated PLIC IRQ | `VIRTIO_SUITE_OK harts=[1 2 4]`, 0 warnings |
| 10 | `BENCH_RUNS=3 BENCH_HARTS="1 2 4" BENCH_REPORT=docs/evidence/perf/ipc-v1-final.md bash scripts/bench-ipc.sh` | 3×`-smp 1/2/4` syscall, notify, yield, call/reply, 1-pair vs 4-pair parallel RPC scalability | `BENCH_IPC_OK harts=[1 2 4] runs=3`, 0 warnings |
| 11 | `cargo test --offline --features std --lib` | Legacy E1 host model regression (kept separate from bare-metal kernel evidence) | `test result: ok. 6 passed; 0 failed` |

## 2. SMP IPC Scalability Comparison (Same Machine, xPack QEMU 9.2.4, 3 Runs Median)

| Metric | BEFORE (`dda23fb`, global `KERNEL_LOCK`) | AFTER Lock-Split (`6444397`) | FINAL v1.0.0 (`7522a4a`) | Final vs Before |
|---|---:|---:|---:|---:|
| `-smp 1` `call_reply` median | 674 ticks (14,140 calls/s) | 214 ticks (39,132 calls/s) | 260 ticks (34,914 calls/s) | **2.59× faster** |
| `-smp 2` `call_reply` median | 871 ticks (10,271 calls/s) | 219 ticks (42,024 calls/s) | 415 ticks (20,866 calls/s) | **2.10× faster** |
| `-smp 4` `call_reply` median | 1,116 ticks (8,347 calls/s) | 245 ticks (34,335 calls/s) | 406 ticks (21,834 calls/s) | **2.75× faster** |
| `-smp 1` `BENCH_PARALLEL` 4-pair | 11,986 calls/s | 26,490 calls/s | 24,408 calls/s | **2.04×** |
| `-smp 2` `BENCH_PARALLEL` 4-pair | 9,499 calls/s | 43,422 calls/s | 28,832 calls/s | **3.04×** |
| `-smp 4` `BENCH_PARALLEL` 4-pair | 8,867 calls/s (1.11× vs 1-pair) | 46,529 calls/s (peak 51,858; 1.86×) | 37,403 calls/s (peak 41,476; **2.39×** vs 1-pair) | **4.22×** |
| SMP Scaling (`1 → 2 → 4` harts, 4-pair) | 11.99k → 9.50k → 8.87k (**-26%**) | 26.49k → 43.42k → 46.53k (**+76%**) | 24.41k → 28.83k → 37.40k (**+53%**) | Monotonic positive scaling |

Raw reports:
- BEFORE: [ipc-before-v1-scalability.txt](../perf/ipc-before-v1-scalability.txt)
- AFTER lock-split: [ipc-after-v1-scalability.md](../perf/ipc-after-v1-scalability.md)
- FINAL v1.0.0: [ipc-v1-final.md](../perf/ipc-v1-final.md)
- Boot baseline: [boot-baseline.md](../perf/boot-baseline.md)

## 3. Evidence Boundary (Honesty Declaration)

- All bare-metal kernel claims above are **E2 (QEMU RV64 `virt`)** evidence from actual command runs on this machine.
- **E3 (physical RV64 development board)** hardware benchmarks/isolation and **mechanized formal proofs** (Coq/Isabelle/Verus) are explicitly scoped to **v2.0** and are NOT claimed here.
